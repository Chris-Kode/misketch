//! What a person may type into a numeric field: a number, arithmetic
//! (`240/3`, `(10+2)*4`), a unit (`24px`, `50%`, `45°`), or a change relative
//! to the current value (`+10`, `*2`, `/4`).

/// A change to a number typed into a field. Apply it to each selected value
/// with [`NumberEdit::apply`], so relative edits work on multi-selections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NumberEdit {
    /// Set the value.
    To(f64),
    /// Add to the value.
    Add(f64),
    /// Multiply the value.
    Multiply(f64),
}

impl NumberEdit {
    /// The value after the edit, given the value before it.
    pub fn apply(self, current: f64) -> f64 {
        match self {
            Self::To(value) => value,
            Self::Add(amount) => current + amount,
            Self::Multiply(factor) => current * factor,
        }
    }
}

/// Reads `input` as a [`NumberEdit`], or `None` if it is not a number,
/// arithmetic or relative change. A leading `+`, `*` or `/` makes the edit
/// relative; a leading `-` is a negative number, as people expect.
pub fn parse(input: &str) -> Option<NumberEdit> {
    let input = input.trim();
    let first = input.chars().next()?;
    let after_first = &input[first.len_utf8()..];
    let (relative, rest) = match first {
        '+' => (Some('+'), after_first),
        '*' | '×' => (Some('*'), after_first),
        '/' | '÷' => (Some('/'), after_first),
        _ => (None, input),
    };
    let value = evaluate(rest)?;
    match relative {
        Some('+') => Some(NumberEdit::Add(value)),
        Some('*') => Some(NumberEdit::Multiply(value)),
        Some(_) if value != 0. => Some(NumberEdit::Multiply(1. / value)),
        Some(_) => None,
        None => Some(NumberEdit::To(value)),
    }
}

/// Evaluates arithmetic with `+ - * /`, parentheses and unit suffixes.
fn evaluate(input: &str) -> Option<f64> {
    let tokens = tokenize(input)?;
    let mut parser = Parser {
        tokens,
        position: 0,
    };
    let value = parser.sum()?;
    (parser.position == parser.tokens.len() && value.is_finite()).then_some(value)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Number(f64),
    Operator(char),
    Open,
    Close,
}

const UNITS: [&str; 4] = ["px", "%", "°", "deg"];

fn tokenize(input: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = input.trim_start();
    while let Some(next) = rest.chars().next() {
        if next.is_ascii_digit() || next == '.' || next == ',' {
            let end = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
                .unwrap_or(rest.len());
            let number: f64 = rest[..end].replace(',', ".").parse().ok()?;
            tokens.push(Token::Number(number));
            rest = &rest[end..];
            if let Some(unit) = UNITS.iter().find(|unit| rest.starts_with(*unit)) {
                rest = &rest[unit.len()..];
            }
        } else {
            tokens.push(match next {
                '+' | '-' | '*' | '/' => Token::Operator(next),
                '×' => Token::Operator('*'),
                '÷' => Token::Operator('/'),
                '(' => Token::Open,
                ')' => Token::Close,
                _ => return None,
            });
            rest = &rest[next.len_utf8()..];
        }
        rest = rest.trim_start();
    }
    Some(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<Token> {
        self.tokens.get(self.position).copied()
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.peek();
        self.position += 1;
        token
    }

    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        while let Some(Token::Operator(operator @ ('+' | '-'))) = self.peek() {
            self.position += 1;
            let right = self.product()?;
            value = if operator == '+' {
                value + right
            } else {
                value - right
            };
        }
        Some(value)
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.unary()?;
        while let Some(Token::Operator(operator @ ('*' | '/'))) = self.peek() {
            self.position += 1;
            let right = self.unary()?;
            value = if operator == '*' {
                value * right
            } else {
                value / right
            };
        }
        Some(value)
    }

    fn unary(&mut self) -> Option<f64> {
        match self.next()? {
            Token::Operator('-') => Some(-self.unary()?),
            Token::Operator('+') => self.unary(),
            Token::Number(number) => Some(number),
            Token::Open => {
                let value = self.sum()?;
                (self.next()? == Token::Close).then_some(value)
            }
            _ => None,
        }
    }
}
