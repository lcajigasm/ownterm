"""Synthetic SSE fixtures for the offline provider contracts."""

import json

CHAT = "OpenAiChatCompletions"
MESSAGES = "AnthropicMessages"
RESPONSES = "OpenAiResponses"
COMMAND = "touch ownterm-test-marker"


def _frame(payload):
    event = f"event: {payload['type']}\n" if "type" in payload else ""
    return f"{event}data: {json.dumps(payload, ensure_ascii=False)}\n\n".encode()


def _chat(model, delta, reason=None):
    choice = {"index": 0, "delta": delta, "finish_reason": reason}
    chunk = _frame({"model": model, "choices": [choice]})
    return chunk + (b"data: [DONE]\n\n" if reason else b"")


def _message(model, block, delta):
    message = {"id": "msg_1", "role": "assistant", "model": model, "content": []}
    return (
        _frame({"type": "message_start", "message": message})
        + _frame({"type": "content_block_start", "index": 0, "content_block": block})
        + _frame({"type": "content_block_delta", "index": 0, "delta": delta})
    )


def _message_end(reason):
    return (
        _frame({"type": "content_block_stop", "index": 0})
        + _frame({"type": "message_delta", "delta": {"stop_reason": reason}})
        + _frame({"type": "message_stop"})
    )


def _completed(model):
    response = {"id": "resp_1", "model": model, "status": "completed"}
    return _frame({"type": "response.completed", "response": response})


def start(protocol: str, model: str, text: str) -> bytes:
    if protocol == CHAT:
        return _chat(model, {"role": "assistant", "content": text})
    if protocol == MESSAGES:
        return _message(
            model, {"type": "text", "text": ""}, {"type": "text_delta", "text": text}
        )
    if protocol == RESPONSES:
        return _frame({"type": "response.output_text.delta", "delta": text})
    raise ValueError(f"Unknown protocol {protocol!r}")


def finish(protocol: str, model: str, text: str) -> bytes:
    """Close the stream after start has already sent the whole text delta."""
    if protocol == CHAT:
        return _chat(model, {}, "stop")
    if protocol == MESSAGES:
        return _message_end("end_turn")
    if protocol == RESPONSES:
        return _completed(model)
    raise ValueError(f"Unknown protocol {protocol!r}")


def tool(protocol: str, model: str) -> bytes:
    """Request a single shell tool for the client's permission prompt."""
    name = "run_shell_command"
    arguments = json.dumps({"command": COMMAND})
    if protocol == CHAT:
        call = {
            "index": 0,
            "id": "call_1",
            "type": "function",
            "function": {"name": name, "arguments": arguments},
        }
        return _chat(model, {"tool_calls": [call]}, "tool_calls")
    if protocol == MESSAGES:
        block = {"type": "tool_use", "id": "toolu_1", "name": name, "input": {}}
        delta = {"type": "input_json_delta", "partial_json": arguments}
        return _message(model, block, delta) + _message_end("tool_use")
    if protocol == RESPONSES:
        item = {
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": name,
        }
        return (
            _frame({"type": "response.output_item.added", "item": item})
            + _frame(
                {
                    "type": "response.function_call_arguments.delta",
                    "item_id": item["id"],
                    "delta": arguments,
                }
            )
            + _completed(model)
        )
    raise ValueError(f"Unknown protocol {protocol!r}")
