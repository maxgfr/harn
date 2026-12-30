#!/bin/sh
set -eu
printf '%s\n' "$@" > args.txt
cat args.txt >> all-args.txt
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
  *"Focus: fail"*)
    printf '%s\n' '{"type":"result","subtype":"error_max_budget_usd","is_error":true,"errors":["Reached maximum budget"],"session_id":"summary-session","total_cost_usd":0.02,"usage":{"input_tokens":10,"output_tokens":2}}'
    exit 1 ;;
  retained-pipes)
    (sleep 8; touch survived) &
    printf '%s\n' '{"type":"result","subtype":"success","result":"finished"}'
    exit 0 ;;
  oversized)
    head -c 8500000 /dev/zero
    exit 0 ;;
  background)
    # A background command outlives the first answer and starts another turn.
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Started."}]}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"fixture-session","result":"Started.","total_cost_usd":0.01,"usage":{"input_tokens":10,"output_tokens":2}}'
    sleep 4
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Finished."}]}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"fixture-session","result":"Finished.","total_cost_usd":0.015,"usage":{"input_tokens":5,"output_tokens":1}}'
    exit 0 ;;
  background-lost)
    # The second turn ends without a result.
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Started."}]}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"fixture-session","result":"Started.","total_cost_usd":0.01,"usage":{"input_tokens":10,"output_tokens":2}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"fixture-session","result":"","total_cost_usd":0.01,"usage":{}}'
    printf '%s\n' '{"type":"stream_event","event":{"type":"message_start"}}'
    printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Finish"}}}'
    exit 0 ;;
  closed-output)
    printf '%s\n' '{"type":"result","subtype":"success","result":"finished"}'
    exec >&-
    sleep 30 ;;
  slow-text)
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"fixture-session"}'
    printf '%s\n' '{"type":"stream_event","event":{"type":"message_start"}}'
    printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Partial"}}}'
    sleep 30 ;;
  long-run)
    # 40 MiB over the run, in tool results of 4 MiB.
    head -c 4000000 /dev/zero | tr '\0' 'x' > big.txt
    for i in 1 2 3 4 5 6 7 8 9 10; do
      printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":"'
      cat big.txt
      printf '"}]}}\n'
    done
    printf '%s\n' '{"type":"result","subtype":"success","result":"Read it all."}'
    exit 0 ;;
  budget)
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Half done."}]}}'
    printf '%s\n' '{"type":"result","subtype":"error_max_budget_usd","is_error":true,"errors":["Reached maximum budget"],"session_id":"fixture-session","total_cost_usd":0.03,"usage":{"input_tokens":10,"output_tokens":2}}'
    exit 1 ;;
  no-total)
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Half done."}]}}'
    printf '%s\n' '{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["fixture error"],"session_id":"fixture-session","usage":{"input_tokens":10,"output_tokens":2}}'
    exit 1 ;;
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
