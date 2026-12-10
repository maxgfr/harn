#!/usr/bin/env bash
set -euo pipefail
cd "$1"
cargo test --offline -q
mkdir -p tests
# Use a unique filename; never replace a test written by the agent.
hidden="$(mktemp tests/bench_hidden_XXXXXXXX)"
mv "$hidden" "$hidden.rs"
hidden="$hidden.rs"
trap 'rm -f "$hidden"' EXIT
cat > "$hidden" <<'RS'
use rpn::{evaluate, Stack};
#[test]
fn operand_order() {
    assert_eq!(evaluate("20 5 / 7 -"), Ok(-3));
    assert_eq!(evaluate("8 2 3 - /"), Ok(-8));
    assert_eq!(evaluate("2 8 -"), Ok(-6));
    assert_eq!(evaluate("0 8 /"), Ok(0));
    assert!(evaluate("8 0 /").is_err());
    assert!(evaluate("-9223372036854775808 -1 /").is_err());
}
#[test]
fn stack_lifo() {
    let mut stack = Stack::new();
    assert_eq!(stack.pop(), None);
    stack.push("first");
    stack.push("second");
    assert_eq!(stack.len(), 2);
    assert_eq!(stack.pop(), Some("second"));
    assert_eq!(stack.pop(), Some("first"));
}
RS
cargo test --offline -q --test "$(basename "$hidden" .rs)"
