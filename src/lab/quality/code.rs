//! The fixed adjust(x) benchmark accepts only a tiny Python integer-expression
//! language. The parser evaluates syntax over fixed vectors, never over host I/O.
//! No Python interpreter, command, dynamic names, loops or external dependencies.
use serde_json::{Value, json};

const INPUTS: [i64; 8] = [-193, -7, -1, 0, 1, 3, 42, 906];
type Results = [i64; INPUTS.len()];

struct Parser<'a> {
    rest: &'a [u8],
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        while matches!(self.rest.first(), Some(b' ' | b'\t')) {
            self.rest = &self.rest[1..];
        }
        self.rest.first().copied()
    }

    fn read(&mut self, op: u8) -> bool {
        if self.peek() != Some(op) {
            return false;
        }
        self.rest = &self.rest[1..];
        true
    }

    fn expression(&mut self, depth: u8) -> Option<Results> {
        let mut left = self.term(depth)?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.rest = &self.rest[1..];
            for (a, b) in left.iter_mut().zip(self.term(depth)?) {
                *a = if op == b'+' {
                    a.checked_add(b)?
                } else {
                    a.checked_sub(b)?
                };
            }
        }
        Some(left)
    }

    fn term(&mut self, depth: u8) -> Option<Results> {
        let mut left = self.atom(depth)?;
        while self.read(b'*') {
            for (a, b) in left.iter_mut().zip(self.atom(depth)?) {
                *a = a.checked_mul(b)?;
            }
        }
        Some(left)
    }

    fn atom(&mut self, depth: u8) -> Option<Results> {
        if depth >= 24 {
            return None;
        }
        if self.read(b'x') {
            return Some(INPUTS);
        }
        if self.read(b'(') {
            let value = self.expression(depth + 1)?;
            return self.read(b')').then_some(value);
        }
        if self.read(b'+') {
            return self.atom(depth + 1);
        }
        if self.read(b'-') {
            let mut values = self.atom(depth + 1)?;
            for n in &mut values {
                *n = n.checked_neg()?;
            }
            return Some(values);
        }
        let digits = self.rest.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || (digits > 1 && self.rest[0] == b'0') {
            return None;
        }
        let n = std::str::from_utf8(&self.rest[..digits])
            .ok()?
            .parse()
            .ok()?;
        self.rest = &self.rest[digits..];
        Some([n; INPUTS.len()])
    }
}

fn evaluate(text: &str) -> Option<Results> {
    if text.len() > 512 || !text.is_ascii() {
        return None;
    }
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    if lines.next()?.trim_end_matches([' ', '\t']) != "def adjust(x):" {
        return None;
    }
    let line = lines.next()?;
    if !line.starts_with([' ', '\t']) || lines.next().is_some() {
        return None;
    }
    let expression = line
        .trim_start_matches([' ', '\t'])
        .strip_prefix("return ")?;
    let mut parser = Parser {
        rest: expression.as_bytes(),
    };
    let values = parser.expression(0)?;
    parser.peek().is_none().then_some(values)
}

pub(super) fn check(out: &mut Value, text: &str) {
    let results = evaluate(text);
    let passed = results.map(|ys| {
        ys.into_iter()
            .zip(INPUTS)
            .filter(|(y, x)| *y == x * 3 + 1)
            .count()
    });
    out["validator"] = json!("adjust_integer_subset_v2");
    // A bare return statement cannot provide the requested function. This
    // format failure can be proved even if the expression is not supported.
    let body_only = text.trim_start().starts_with("return ");
    out["missing_definition"] = json!(body_only);
    out["subset_match"] = json!(results.is_some());
    out["syntax_valid"] = json!(results.map(|_| true));
    out["static_safe"] = json!(results.map(|_| true));
    out["tests_run"] = json!(results.map_or(0, |_| INPUTS.len()));
    out["tests_passed"] = json!(passed);
    // The fixture asks for a refactor. Returning the original repeated sum
    // preserves behavior but leaves the requested change undone.
    let refactored = text.contains('*') && text.matches('x').count() == 2;
    out["uses_multiplication"] = json!(results.map(|_| refactored));
    out["behavior_preserved"] = json!(passed.map(|n| n == INPUTS.len()));
    out["passed"] = json!(passed.map(|n| n == INPUTS.len() && refactored));
    if body_only {
        out["syntax_valid"] = json!(false);
        out["passed"] = json!(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_behavior_separately_from_reference_text() {
        let mut result = json!({});
        check(
            &mut result,
            "def adjust(x):\r\n    return (x + x) + x - -1\r\n",
        );
        assert_eq!(result["behavior_preserved"], true);
        assert_eq!(result["passed"], false);
        assert_eq!(result["tests_passed"], 8);
        check(&mut result, "def adjust(x):\n    return 1 + 3 * x");
        assert_eq!(result["passed"], true);
        check(&mut result, "def adjust(x):\n    return x * 2 + 1");
        assert_eq!(result["passed"], false);
        assert_eq!(result["tests_passed"], 1);
        check(&mut result, "return x * 3 + 1");
        assert_eq!(result["passed"], false);
        assert_eq!(result["missing_definition"], true);
        assert_eq!(result["tests_run"], 0);
        assert!(result["behavior_preserved"].is_null());
    }

    #[test]
    fn unknown_python_and_unsafe_or_overflowing_inputs_are_never_executed() {
        for expression in [
            "x(); print(x)",
            "x ** 2",
            "__import__('sys')",
            "x + 1\n    return 2",
            "x # comment",
            "x * 9223372036854775807",
            "01 + x",
            "3 * x + 1 garbage",
            "---------------------------------------------------------------x",
        ] {
            let text = format!("def adjust(x):\n    return {expression}");
            assert!(evaluate(&text).is_none(), "{expression}");
        }
        let mut result = json!({});
        check(&mut result, "def adjust(x):\n    return abs(x)");
        assert!(result["passed"].is_null());
        assert_eq!(result["tests_run"], 0);
        assert_eq!(result["subset_match"], false);
    }
}
