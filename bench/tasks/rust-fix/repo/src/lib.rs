pub struct Stack<T>(Vec<T>);

impl<T> Stack<T> {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, value: T) {
        self.0.push(value);
    }

    pub fn pop(&mut self) -> Option<T> {
        self.0.pop()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// Evaluate whitespace-separated reverse Polish notation with integer operands.
pub fn evaluate(expression: &str) -> Result<i64, &'static str> {
    let mut stack = Stack::new();
    for token in expression.split_whitespace() {
        match token {
            "+" | "-" | "*" | "/" => {
                let left: i64 = stack.pop().ok_or("missing operand")?;
                let right: i64 = stack.pop().ok_or("missing operand")?;
                let value = match token {
                    "+" => left.checked_add(right),
                    "-" => left.checked_sub(right),
                    "*" => left.checked_mul(right),
                    "/" => left.checked_div(right),
                    _ => unreachable!(),
                }.ok_or("invalid arithmetic")?;
                stack.push(value);
            }
            number => stack.push(number.parse().map_err(|_| "invalid token")?),
        }
    }
    if stack.len() != 1 {
        return Err("expected one result");
    }
    stack.pop().ok_or("empty expression")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_multiplies() {
        assert_eq!(evaluate("2 3 + 4 *"), Ok(20));
    }

    #[test]
    fn subtracts_and_divides() {
        assert_eq!(evaluate("12 3 -"), Ok(9));
        assert_eq!(evaluate("12 3 /"), Ok(4));
    }

    #[test]
    fn rejects_bad_expression() {
        assert!(evaluate("2 +").is_err());
        assert!(evaluate("2 3").is_err());
    }
}
