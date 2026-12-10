#!/usr/bin/env bash
set -euo pipefail
cd "$1"
export CARGO_NET_OFFLINE=true
cargo test --offline -q
listing="$(cargo test --offline -q -- --list)"
if ! grep ': test$' <<< "$listing" | grep -vq '^tests::area_formulas: test$'; then
  echo "Add tests for the new API." >&2
  exit 1
fi
mkdir -p tests
hidden="$(mktemp tests/bench_hidden_XXXXXXXX)"
mv "$hidden" "$hidden.rs"
hidden="$hidden.rs"
trap 'rm -f "$hidden"' EXIT
cat > "$hidden" <<'RS'
use geometry::{Circle, Rectangle, Shape, Triangle, total_area};

struct Custom(f64);
impl Shape for Custom {
    fn area(&self) -> f64 { self.0 }
}

#[test]
fn mixed_collections() {
    let circle = Circle { radius: 2.0 };
    let rectangle = Rectangle { width: 3.5, height: 4.0 };
    let triangle = Triangle { base: 3.0, height: 5.0 };
    let expected = circle.area() + 14.0 + 7.5;
    let refs: [&dyn Shape; 3] = [&circle, &rectangle, &triangle];
    assert!((total_area(&refs[..]) - expected).abs() < 1e-10);
    assert!((total_area(refs.iter().copied()) - expected).abs() < 1e-10);
    let boxed: Vec<Box<dyn Shape>> = vec![
        Box::new(circle), Box::new(rectangle), Box::new(triangle), Box::new(Custom(8.75))
    ];
    assert!((total_area(&boxed) - expected - 8.75).abs() < 1e-10);
    assert!((total_area(boxed.iter().map(|s| s.as_ref())) - expected - 8.75).abs() < 1e-10);
    assert!((total_area(boxed) - expected - 8.75).abs() < 1e-10);
    assert_eq!(total_area(std::iter::empty::<&dyn Shape>()), 0.0);
    let empty: Vec<Box<dyn Shape>> = Vec::new();
    assert_eq!(total_area(empty), 0.0);
}

#[test]
fn display_shapes() {
    assert_eq!(Circle { radius: 0.125 }.to_string(), "Circle(radius=0.125)");
    assert_eq!(format!("{}", Circle { radius: 9.0 }), "Circle(radius=9)");
    assert_eq!(Rectangle { width: 1.5, height: 0.0 }.to_string(), "Rectangle(width=1.5, height=0)");
    assert_eq!(Triangle { base: 9.25, height: 2.0 }.to_string(), "Triangle(base=9.25, height=2)");
}
RS
cargo test --offline -q --test "$(basename "$hidden" .rs)"
