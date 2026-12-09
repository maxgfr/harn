#!/bin/sh
set -eu
printf '%s\n' "$@" > args.txt
cat > prompt.txt
if [ "${ANTHROPIC_API_KEY+x}" = x ]; then
  printf 'present' > api-key-state.txt
else
  printf 'absent' > api-key-state.txt
fi
if [ "$(cat prompt.txt)" = cancel ]; then
  (sleep 2; touch survived) &
  wait
  exit 0
fi
case "$(cat prompt.txt)" in
  retained-pipes)
    (sleep 8; touch survived) &
    printf '%s\n' '{"type":"result","subtype":"success","result":"finished"}'
    exit 0 ;;
  oversized)
    head -c 8500000 /dev/zero
    exit 0 ;;
  nested)
    cat <<'JSON'
{"type":"assistant","message":{"content":[{"type":"text","text":"Checking."}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"Final."}]}}
{"type":"assistant","parent_tool_use_id":"child","message":{"content":[{"type":"text","text":"Worker."}]}}
{"type":"result","parent_tool_use_id":"child","subtype":"success","result":"Worker."}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"one","name":"Read","input":{}}]}}
{"type":"result","subtype":"success"}
JSON
    exit 0 ;;
  partial-only)
    cat <<'JSON'
{"type":"stream_event","event":{"type":"message_start"}}
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Final."}}}
{"type":"result","subtype":"success","result":"Final."}
JSON
    exit 0 ;;
esac
if [ "$(cat prompt.txt)" = stderr-error ]; then
  # More than a pipe buffer, followed by the useful diagnostic.
  awk 'BEGIN { for (i=0; i<10000; i++) print "padding" }' >&2
  printf 'fixture not logged in\n' >&2
  exit 1
fi
if [ "$(cat prompt.txt)" = error ]; then
  printf '%s\n' '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["fixture error"],"session_id":"fixture-session"}'
  exit 1
fi
cat <<'JSON'
{"type":"system","subtype":"init","session_id":"fixture-session","model":"claude-sonnet","tools":["Read"]}
{"type":"stream_event","session_id":"fixture-session","event":{"type":"message_start","message":{"id":"msg_1","content":[]}}}
{"type":"stream_event","session_id":"fixture-session","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking."}}}
{"type":"assistant","session_id":"fixture-session","message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"Checking."},{"type":"tool_use","id":"toolu_1","name":"Read","input":{"file_path":"sample.txt"}}]}}
{"type":"user","session_id":"fixture-session","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"sample","is_error":false}]}}
{"type":"stream_event","session_id":"fixture-session","event":{"type":"message_start","message":{"id":"msg_2","content":[]}}}
{"type":"stream_event","session_id":"fixture-session","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done."}}}
{"type":"assistant","session_id":"fixture-session","message":{"id":"msg_2","role":"assistant","content":[{"type":"text","text":"Done."}]}}
{"type":"result","subtype":"success","is_error":false,"session_id":"fixture-session","result":"Done.","total_cost_usd":0.0123,"usage":{"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":30,"cache_creation_input_tokens":5}}
JSON
