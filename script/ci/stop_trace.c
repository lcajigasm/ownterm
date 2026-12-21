// Final ETW loss counters must come from the stop operation, not a preceding query.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <evntrace.h>
#include <stdio.h>
#include <stddef.h>
#include <wchar.h>

typedef struct {
    EVENT_TRACE_PROPERTIES properties;
    WCHAR session[1025];
    WCHAR path[1025];
} Trace;

int wmain(int argc, wchar_t **argv) {
    if (argc != 2 || wcsncmp(argv[1], L"OwnTerm-", 8) || wcslen(argv[1]) != 40)
        return 2;
    Trace trace = {0};
    EVENT_TRACE_PROPERTIES *p = &trace.properties;
    p->Wnode.BufferSize = sizeof(trace);
    p->Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p->LoggerNameOffset = offsetof(Trace, session);
    p->LogFileNameOffset = offsetof(Trace, path);
    ULONG result = ControlTraceW(0, argv[1], p, EVENT_TRACE_CONTROL_STOP);
    if (result != ERROR_SUCCESS || p->EventsLost || p->LogBuffersLost || p->RealTimeBuffersLost ||
        !p->BuffersWritten) {
        fprintf(stderr, "ETW stop %lu, lost %lu events, %lu log buffers, %lu realtime buffers\n",
                result, p->EventsLost, p->LogBuffersLost, p->RealTimeBuffersLost);
        return 1;
    }
    return 0;
}
