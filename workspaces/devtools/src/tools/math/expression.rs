use super::*;
use std::f64::consts::{E, PI, TAU};

pub fn calculate(r: &Request) -> Done {
    let mut rows = Vec::new();
    for (i, line) in r.text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        limit(line.len(), 4096, "Each expression must be at most 4 KiB.")?;
        let line = line.replace('−', "-").replace('×', "*").replace('÷', "/");
        let mut parser = Parser {
            input: &line,
            offset: 0,
            degrees: r.arg(0) == "Degrees",
        };
        let result = parser.expr(0, 0).and_then(|result| {
            if parser.next().is_some() {
                Err("Expected an operator or end of expression.".into())
            } else {
                Ok(result)
            }
        });
        rows.push(fmt(result.map_err(|e| {
            format!("Line {}, byte {}: {e}", i + 1, parser.offset + 1)
        })?));
    }
    if rows.is_empty() {
        return Err("Enter a calculation, for example (17 + 9) / 2.".into());
    }
    plain(rows.join("\n"))
}

struct Parser<'a> {
    input: &'a str,
    offset: usize,
    degrees: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.offset).copied()
    }

    fn next(&mut self) -> Option<u8> {
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.offset += 1;
        }
        self.peek()
    }

    fn require(&mut self, expected: u8) -> Result<(), String> {
        if self.next() != Some(expected) {
            return Err(format!("Expected '{}'.", expected as char));
        }
        self.offset += 1;
        Ok(())
    }

    fn expr(&mut self, min_power: u8, depth: usize) -> Result<f64, String> {
        limit(depth, 48, "Expression is nested too deeply.")?;
        let mut left = match self.next() {
            Some(op @ (b'-' | b'+')) => {
                self.offset += 1;
                let x = self.expr(5, depth + 1)?;
                if op == b'-' { -x } else { x }
            }
            Some(b'(') => {
                self.offset += 1;
                let x = self.expr(0, depth + 1)?;
                self.require(b')')?;
                x
            }
            Some(b'0'..=b'9' | b'.') => self.literal()?,
            Some(c) if c.is_ascii_alphabetic() => self.named(depth)?,
            _ => return Err("Expected a number, parenthesis or supported function.".into()),
        };
        while let Some(operator) = self.next() {
            // The right binding power makes exponentiation right-associative.
            let (power, right_power) = match operator {
                b'+' | b'-' => (1, 2),
                b'*' | b'/' | b'%' => (3, 4),
                b'^' => (6, 5),
                _ => break,
            };
            if power < min_power {
                break;
            }
            self.offset += 1;
            let right = self.expr(right_power, depth + 1)?;
            left = finite(match operator {
                b'+' => left + right,
                b'-' => left - right,
                b'*' => left * right,
                b'/' | b'%' if right == 0. => return Err("Division by zero.".into()),
                b'/' => left / right,
                b'%' => left % right,
                _ => left.powf(right),
            })?;
        }
        Ok(left)
    }

    fn literal(&mut self) -> Result<f64, String> {
        let start = self.offset;
        while matches!(self.peek(), Some(b'0'..=b'9' | b'.')) {
            self.offset += 1;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.offset += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.offset += 1;
            }
        }
        number(&self.input[start..self.offset], "Literal")
    }

    fn named(&mut self, depth: usize) -> Result<f64, String> {
        let start = self.offset;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.offset += 1;
        }
        let name = &self.input[start..self.offset];
        match name {
            "pi" => return Ok(PI),
            "e" => return Ok(E),
            "tau" => return Ok(TAU),
            _ => {}
        }
        self.require(b'(')?;
        let x = self.expr(0, depth + 1)?;
        let angle = if self.degrees { x.to_radians() } else { x };
        let result = match name {
            "min" | "max" => {
                self.require(b',')?;
                let y = self.expr(0, depth + 1)?;
                if name == "min" { x.min(y) } else { x.max(y) }
            }
            "sin" => angle.sin(),
            "cos" => angle.cos(),
            "tan" if angle.cos().abs() < 1e-15 => {
                return Err("Tangent is undefined at this angle.".into());
            }
            "tan" => angle.tan(),
            "abs" => x.abs(),
            "sqrt" if x < 0. => return Err("Square root requires a nonnegative value.".into()),
            "sqrt" => x.sqrt(),
            "ln" | "log" if x <= 0. => return Err("Logarithms require a positive value.".into()),
            "ln" => x.ln(),
            "log" => x.log10(),
            "round" => x.round(),
            "floor" => x.floor(),
            "ceil" => x.ceil(),
            _ => return Err(format!("Unknown function '{name}'.")),
        };
        self.require(b')')?;
        finite(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honors_precedence_signs_scientific_notation_and_angle_mode() {
        let (tool, mut r) = sample("calculator");
        r.options[0] = "Degrees".into();
        r.text = "-2^2\n2^3^2\n1e-3 * 500\nsin(90)\n2^-3".into();
        assert_eq!(tool.run(&r).unwrap().text, "-4\n512\n0.5\n1\n0.125");
    }

    #[test]
    fn invalid_operands_and_excessive_nesting_return_errors() {
        let (tool, mut r) = sample("calculator");
        for input in [
            "1 / 0",
            "1+(2",
            "sqrt(-1)",
            "2x",
            "foo(0)",
            "1e999",
            &"(".repeat(500),
        ] {
            r.text = input.into();
            assert!(tool.run(&r).is_err(), "{input}");
        }
    }
}
