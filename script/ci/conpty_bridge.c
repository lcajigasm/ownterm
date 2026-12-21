// Windows 10 1809+. Run one executable in ConPTY, with raw pipes to the test driver.
#if !defined(_WIN32_WINNT) || _WIN32_WINNT < 0x0A00
#undef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#if !defined(NTDDI_VERSION) || NTDDI_VERSION < 0x0A000006
#undef NTDDI_VERSION
#define NTDDI_VERSION 0x0A000006
#endif
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

enum { TIME_LIMIT = 180000, EXIT_GRACE = 3000, DRAIN_LIMIT = 5000, FORCED_EXIT = 137 };

typedef struct {
    HANDLE source, destination;
} Relay;

static void fail(const char *operation, DWORD error) {
    fprintf(stderr, "conpty_bridge: %s failed (0x%08lx)\n", operation, error);
    ExitProcess(125);
}

#define CHECK(call)                                                                                \
    do {                                                                                           \
        if (!(call))                                                                               \
            fail(#call, GetLastError());                                                           \
    } while (0)

static DWORD WINAPI relay(void *arg) {
    const Relay *pipe = arg;
    BYTE buffer[8192];
    DWORD size;
    for (;;) {
        if (!ReadFile(pipe->source, buffer, sizeof(buffer), &size, NULL))
            return GetLastError() == ERROR_BROKEN_PIPE ? 0 : 1;
        if (!size)
            return 0;
        for (DWORD offset = 0; offset < size;) {
            DWORD sent;
            if (!WriteFile(pipe->destination, buffer + offset, size - offset, &sent, NULL) || !sent)
                return 1;
            offset += sent;
        }
    }
}

static DWORD WINAPI close_console(void *console) {
    // Older versions of conhost block here until the last frame has been drained.
    ClosePseudoConsole(console);
    return 0;
}

static BOOL absolute_path(const wchar_t *path) {
    return (path[0] == L'\\' && path[1] == L'\\') ||
           (((path[0] >= L'A' && path[0] <= L'Z') || (path[0] >= L'a' && path[0] <= L'z')) &&
            path[1] == L':' && (path[2] == L'\\' || path[2] == L'/'));
}

int wmain(int argc, wchar_t **argv) {
    BOOL force = argc == 3 && wcscmp(argv[2], L"--terminate-on-eof") == 0;
    if ((argc != 2 && !force) || !absolute_path(argv[1]) || wcschr(argv[1], L'"') ||
        wcslen(argv[1]) > 32764) {
        fputs("Usage: conpty_bridge.exe <absolute executable path> [--terminate-on-eof]\n", stderr);
        return 125;
    }
    static wchar_t command[32767];
    command[0] = L'"';
    wcscpy(command + 1, argv[1]);
    wcscat(command, L"\"");

    static Relay input, output;
    input.source = GetStdHandle(STD_INPUT_HANDLE);
    output.destination = GetStdHandle(STD_OUTPUT_HANDLE);
    if (GetFileType(input.source) != FILE_TYPE_PIPE ||
        GetFileType(output.destination) != FILE_TYPE_PIPE)
        fail("expected stdin and stdout pipes", ERROR_INVALID_HANDLE);

    HANDLE job = CreateJobObjectW(NULL, NULL);
    CHECK(job);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    CHECK(SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits, sizeof(limits)));

    HANDLE reader, writer;
    CHECK(CreatePipe(&reader, &input.destination, NULL, 0));
    CHECK(CreatePipe(&output.source, &writer, NULL, 0));
    HPCON console;
    HRESULT hr = CreatePseudoConsole((COORD){120, 36}, reader, writer, 0, &console);
    if (FAILED(hr))
        fail("CreatePseudoConsole", (DWORD)hr);
    CloseHandle(reader);
    CloseHandle(writer);

    STARTUPINFOEXW startup = {0};
    startup.StartupInfo.cb = sizeof(startup);
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(NULL, 2, 0, &size);
    CHECK(size);
    startup.lpAttributeList = HeapAlloc(GetProcessHeap(), 0, size);
    CHECK(startup.lpAttributeList);
    CHECK(InitializeProcThreadAttributeList(startup.lpAttributeList, 2, 0, &size));
    CHECK(UpdateProcThreadAttribute(startup.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                                    console, sizeof(console), NULL, NULL));
    // Enroll at creation so even a hard kill of the bridge cannot orphan the new child.
    CHECK(UpdateProcThreadAttribute(startup.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                                    &job, sizeof(job), NULL, NULL));
    HANDLE drain = CreateThread(NULL, 0, relay, &output, 0, NULL);
    CHECK(drain);
    PROCESS_INFORMATION process = {0};
    CHECK(CreateProcessW(argv[1], command, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT, NULL,
                         NULL, &startup.StartupInfo, &process));
    DeleteProcThreadAttributeList(startup.lpAttributeList);
    HeapFree(GetProcessHeap(), 0, startup.lpAttributeList);
    CloseHandle(process.hThread);

    HANDLE feed = CreateThread(NULL, 0, relay, &input, 0, NULL);
    CHECK(feed);
    HANDLE running[] = {process.hProcess, feed, drain};
    DWORD result = WaitForMultipleObjects(3, running, FALSE, TIME_LIMIT);
    if (force) {
        // The driver closes its input after checking the first command. Keep the ConPTY
        // input pipe open so the child cannot mistake this for an interactive EOF.
        DWORD status;
        if (result != WAIT_OBJECT_0 + 1)
            fail("expected driver EOF before client exit", ERROR_INVALID_DATA);
        CHECK(GetExitCodeThread(feed, &status));
        if (status != 0 || WaitForSingleObject(process.hProcess, 0) != WAIT_TIMEOUT)
            fail("expected live child at driver EOF", ERROR_INVALID_DATA);
        CHECK(TerminateProcess(process.hProcess, FORCED_EXIT));
        result = WaitForSingleObject(process.hProcess, EXIT_GRACE);
    } else if (result == WAIT_OBJECT_0 + 1 || result == WAIT_OBJECT_0 + 2)
        result = WaitForSingleObject(process.hProcess, EXIT_GRACE);
    DWORD code;
    if (result == WAIT_TIMEOUT) {
        fputs("conpty_bridge: child did not exit within the deadline\n", stderr);
        code = 124;
    } else {
        CHECK(result == WAIT_OBJECT_0);
        CHECK(GetExitCodeProcess(process.hProcess, &code));
        if (force && code != FORCED_EXIT)
            fail("unexpected child exit code", ERROR_INVALID_DATA);
    }
    CloseHandle(job);
    CloseHandle(process.hProcess);
    HANDLE closing[] = {drain, CreateThread(NULL, 0, close_console, console, 0, NULL)};
    CHECK(closing[1]);
    if (WaitForMultipleObjects(2, closing, TRUE, DRAIN_LIMIT) != WAIT_OBJECT_0)
        fail("output drain", ERROR_TIMEOUT);
    // The controller can keep stdin open while it waits for our status.
    ExitProcess(code);
}
