use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;

/// Evaluates a boolean assertion expression against a map of saved JSON variables.
///
/// Supported syntax:
/// - Variables & nested paths: `holders.total_actions`, `after.pos[1]`, `player.inventory.len`
/// - Built-in functions: `len(x)`, `abs(x)`, `contains(haystack, needle)`, `str(x)`
/// - Literals: `true`, `false`, `null`, numbers (`44`, `-0.8`), `'single'` or `"double"` strings
/// - Arithmetic: `+`, `-`, `*`, `/`
/// - Comparisons: `==`, `!=`, `<`, `<=`, `>`, `>=`, `contains`, `starts_with`, `ends_with`, `matches`
/// - Logical: `&&`, `||`, `!`, parentheses `(...)`
pub fn eval_bool_expr(expr: &str, vars: &HashMap<String, Value>) -> Result<bool> {
    let val = eval_expr(expr, vars)?;
    match val {
        Value::Bool(b) => Ok(b),
        other => bail!("Expression `{expr}` evaluated to non-boolean value: {other}"),
    }
}

pub fn eval_expr(expr: &str, vars: &HashMap<String, Value>) -> Result<Value> {
    let tokens = tokenize(expr)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        vars,
    };
    let val = parser.parse_or()?;
    if parser.pos < parser.tokens.len() {
        bail!(
            "Unexpected trailing token {:?} in expression `{expr}`",
            parser.tokens[parser.pos]
        );
    }
    Ok(val)
}

/// Interpolates `${var.path}` placeholders inside string values recursively across a JSON value.
pub fn interpolate_value(value: &Value, vars: &HashMap<String, Value>) -> Result<Value> {
    match value {
        Value::String(s) => {
            // Exact match `${...}` preserves native JSON type (numbers, arrays, objects)
            if s.starts_with("${") && s.ends_with('}') && s[2..s.len() - 1].find("${").is_none() {
                let inner = s[2..s.len() - 1].trim();
                return eval_expr(inner, vars);
            }
            let mut out = String::with_capacity(s.len());
            let mut rest = s.as_str();
            while let Some(start) = rest.find("${") {
                out.push_str(&rest[..start]);
                let after = &rest[start + 2..];
                if let Some(end) = after.find('}') {
                    let inner = after[..end].trim();
                    let evaluated = eval_expr(inner, vars)?;
                    match evaluated {
                        Value::String(sv) => out.push_str(&sv),
                        other => out.push_str(&other.to_string()),
                    }
                    rest = &after[end + 1..];
                } else {
                    out.push_str("${");
                    rest = after;
                }
            }
            out.push_str(rest);
            Ok(Value::String(out))
        }
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(interpolate_value(item, vars)?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                out.insert(k.clone(), interpolate_value(v, vars)?);
            }
            Ok(Value::Object(out))
        }
        other => Ok(other.clone()),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    Number(f64),
    Str(String),
    Bool(bool),
    Null,
    Dot,
    Comma,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Plus,
    Minus,
    Star,
    Slash,
    Bang,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

fn tokenize(input: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '.' => {
                tokens.push(Token::Dot);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '!' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Ne);
                    i += 2;
                } else {
                    tokens.push(Token::Bang);
                    i += 1;
                }
            }
            '=' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Eq);
                    i += 2;
                } else {
                    bail!("Unexpected '=' (did you mean '=='?) in `{input}`");
                }
            }
            '<' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            '&' if i + 1 < chars.len() && chars[i + 1] == '&' => {
                tokens.push(Token::And);
                i += 2;
            }
            '|' if i + 1 < chars.len() && chars[i + 1] == '|' => {
                tokens.push(Token::Or);
                i += 2;
            }
            '\'' | '"' => {
                let quote = c;
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        match chars[i + 1] {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            other => s.push(other),
                        }
                        i += 2;
                    } else if chars[i] == quote {
                        i += 1;
                        closed = true;
                        break;
                    } else {
                        s.push(chars[i]);
                        i += 1;
                    }
                }
                if !closed {
                    bail!("Unterminated string literal in `{input}`");
                }
                tokens.push(Token::Str(s));
            }
            c if c.is_ascii_digit() => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let raw: String = chars[start..i].iter().collect();
                let n: f64 = raw
                    .parse()
                    .map_err(|_| anyhow!("Invalid number `{raw}` in `{input}`"))?;
                tokens.push(Token::Number(n));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                {
                    // Avoid swallowing '-' when it's subtraction (only keep '-' if preceded by ident? Better: don't include '-' in ident)
                    if chars[i] == '-' {
                        break;
                    }
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                match word.as_str() {
                    "true" => tokens.push(Token::Bool(true)),
                    "false" => tokens.push(Token::Bool(false)),
                    "null" => tokens.push(Token::Null),
                    _ => tokens.push(Token::Ident(word)),
                }
            }
            other => bail!("Unexpected character '{other}' in expression `{input}`"),
        }
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    vars: &'a HashMap<String, Value>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_or(&mut self) -> Result<Value> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.next();
            let right = self.parse_and()?;
            left = Value::Bool(as_bool(&left)? || as_bool(&right)?);
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Value> {
        let mut left = self.parse_comparison()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.next();
            let right = self.parse_comparison()?;
            left = Value::Bool(as_bool(&left)? && as_bool(&right)?);
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Value> {
        let mut left = self.parse_add()?;
        loop {
            match self.peek() {
                Some(Token::Eq) => {
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(values_equal(&left, &right));
                }
                Some(Token::Ne) => {
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(!values_equal(&left, &right));
                }
                Some(Token::Lt) => {
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(as_f64(&left)? < as_f64(&right)?);
                }
                Some(Token::Le) => {
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(as_f64(&left)? <= as_f64(&right)?);
                }
                Some(Token::Gt) => {
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(as_f64(&left)? > as_f64(&right)?);
                }
                Some(Token::Ge) => {
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(as_f64(&left)? >= as_f64(&right)?);
                }
                Some(Token::Ident(op))
                    if matches!(op.as_str(), "contains" | "starts_with" | "ends_with" | "matches") =>
                {
                    let op = op.clone();
                    self.next();
                    let right = self.parse_add()?;
                    left = Value::Bool(eval_string_or_collection_op(&op, &left, &right)?);
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<Value> {
        let mut left = self.parse_mul()?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.next();
                    let right = self.parse_mul()?;
                    left = match (&left, &right) {
                        (Value::String(a), Value::String(b)) => Value::String(format!("{a}{b}")),
                        _ => num_value(as_f64(&left)? + as_f64(&right)?),
                    };
                }
                Some(Token::Minus) => {
                    self.next();
                    let right = self.parse_mul()?;
                    left = num_value(as_f64(&left)? - as_f64(&right)?);
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Value> {
        let mut left = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.next();
                    let right = self.parse_unary()?;
                    left = num_value(as_f64(&left)? * as_f64(&right)?);
                }
                Some(Token::Slash) => {
                    self.next();
                    let right = self.parse_unary()?;
                    let denom = as_f64(&right)?;
                    if denom == 0.0 {
                        bail!("Division by zero in expression");
                    }
                    left = num_value(as_f64(&left)? / denom);
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Value> {
        match self.peek() {
            Some(Token::Bang) => {
                self.next();
                let v = self.parse_unary()?;
                Ok(Value::Bool(!as_bool(&v)?))
            }
            Some(Token::Minus) => {
                self.next();
                let v = self.parse_unary()?;
                Ok(num_value(-as_f64(&v)?))
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Value> {
        let mut val = self.parse_primary()?;
        loop {
            match self.peek() {
                Some(Token::Dot) => {
                    self.next();
                    let field = match self.next() {
                        Some(Token::Ident(f)) => f,
                        other => bail!("Expected field name after '.', got {other:?}"),
                    };
                    if field == "len" {
                        val = match &val {
                            Value::Array(a) => Value::from(a.len() as u64),
                            Value::String(s) => Value::from(s.len() as u64),
                            Value::Object(m) => Value::from(m.len() as u64),
                            Value::Null => Value::from(0u64),
                            other => bail!("Cannot access `.len` on {other}"),
                        };
                    } else {
                        val = match &val {
                            Value::Object(map) => map.get(&field).cloned().unwrap_or(Value::Null),
                            Value::Null => Value::Null,
                            other => bail!("Cannot access field `.{field}` on {other}"),
                        };
                    }
                }
                Some(Token::LBracket) => {
                    self.next();
                    let idx_val = self.parse_or()?;
                    if !matches!(self.next(), Some(Token::RBracket)) {
                        bail!("Expected ']' after index expression");
                    }
                    val = match (&val, &idx_val) {
                        (Value::Array(arr), Value::Number(n)) => {
                            let idx = n.as_u64().or_else(|| n.as_f64().map(|f| f as u64))
                                .ok_or_else(|| anyhow!("Invalid array index {n}"))? as usize;
                            arr.get(idx).cloned().unwrap_or(Value::Null)
                        }
                        (Value::Object(map), Value::String(k)) => {
                            map.get(k).cloned().unwrap_or(Value::Null)
                        }
                        (Value::Null, _) => Value::Null,
                        _ => bail!("Cannot index {val} with {idx_val}"),
                    };
                }
                _ => break,
            }
        }
        Ok(val)
    }

    fn parse_primary(&mut self) -> Result<Value> {
        match self.next() {
            Some(Token::Bool(b)) => Ok(Value::Bool(b)),
            Some(Token::Null) => Ok(Value::Null),
            Some(Token::Number(n)) => Ok(num_value(n)),
            Some(Token::Str(s)) => Ok(Value::String(s)),
            Some(Token::LParen) => {
                let v = self.parse_or()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    bail!("Expected ')' in expression");
                }
                Ok(v)
            }
            Some(Token::Ident(name)) => {
                // Function call?
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_or()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Token::RParen)) {
                        bail!("Expected ')' after arguments to {name}()");
                    }
                    return eval_builtin(&name, &args);
                }
                Ok(self.vars.get(&name).cloned().unwrap_or(Value::Null))
            }
            other => bail!("Unexpected token {other:?} in expression"),
        }
    }
}

fn eval_builtin(name: &str, args: &[Value]) -> Result<Value> {
    match name {
        "len" => {
            if args.len() != 1 {
                bail!("len() expects 1 argument");
            }
            Ok(match &args[0] {
                Value::Array(a) => Value::from(a.len() as u64),
                Value::String(s) => Value::from(s.len() as u64),
                Value::Object(m) => Value::from(m.len() as u64),
                Value::Null => Value::from(0u64),
                other => bail!("len() unsupported for {other}"),
            })
        }
        "abs" => {
            if args.len() != 1 {
                bail!("abs() expects 1 argument");
            }
            Ok(num_value(as_f64(&args[0])?.abs()))
        }
        "str" => {
            if args.len() != 1 {
                bail!("str() expects 1 argument");
            }
            Ok(Value::String(match &args[0] {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }))
        }
        "contains" => {
            if args.len() != 2 {
                bail!("contains() expects 2 arguments");
            }
            Ok(Value::Bool(eval_string_or_collection_op(
                "contains", &args[0], &args[1],
            )?))
        }
        other => bail!("Unknown function `{other}()`"),
    }
}

fn eval_string_or_collection_op(op: &str, left: &Value, right: &Value) -> Result<bool> {
    match op {
        "contains" => match left {
            Value::String(s) => Ok(s.contains(&value_to_str(right))),
            Value::Array(arr) => Ok(arr.iter().any(|item| {
                values_equal(item, right) || item.to_string().contains(&value_to_str(right))
            })),
            Value::Object(map) => Ok(map.contains_key(&value_to_str(right))),
            _ => Ok(false),
        },
        "starts_with" => Ok(value_to_str(left).starts_with(&value_to_str(right))),
        "ends_with" => Ok(value_to_str(left).ends_with(&value_to_str(right))),
        "matches" => {
            let pat = value_to_str(right);
            let re = Regex::new(&pat)?;
            Ok(re.is_match(&value_to_str(left)))
        }
        _ => bail!("Unknown operator {op}"),
    }
}

fn value_to_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    if let (Some(fa), Some(fb)) = (a.as_f64(), b.as_f64()) {
        return (fa - fb).abs() < 1e-9;
    }
    a == b
}

fn as_f64(v: &Value) -> Result<f64> {
    v.as_f64()
        .ok_or_else(|| anyhow!("Expected number, found {v}"))
}

fn as_bool(v: &Value) -> Result<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => bail!("Expected boolean, found {other}"),
    }
}

fn num_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.is_finite() && n >= (i64::MIN as f64) && n <= (i64::MAX as f64) {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn evaluates_plan_examples() {
        let mut vars = HashMap::new();
        vars.insert("holders".into(), json!({"total_actions": 44}));
        vars.insert("before".into(), json!({"pos": [0.5, 65.0, 0.5]}));
        vars.insert("after".into(), json!({"pos": [0.5, 66.2, 0.5]}));
        vars.insert(
            "screen1".into(),
            json!({"class_name": "com.example.mod.client.gui.ExampleScreen", "widgets": [{"message": "Next"}]}),
        );

        assert!(eval_bool_expr("holders.total_actions == 44", &vars).unwrap());
        assert!(eval_bool_expr("after.pos[1] > before.pos[1] + 0.8", &vars).unwrap());
        assert!(eval_bool_expr(
            "screen1.class_name == 'com.example.mod.client.gui.ExampleScreen'",
            &vars
        )
        .unwrap());
        assert!(eval_bool_expr("screen1.widgets.len == 1 && screen1.widgets[0].message contains 'Ne'", &vars).unwrap());
    }

    #[test]
    fn interpolates_variables() {
        let mut vars = HashMap::new();
        vars.insert("p".into(), json!({"name": "alice", "x": 12}));
        let val = json!({"cmd": "tp ${p.name} ${p.x} 64 0", "exact": "${p.x}"});
        let out = interpolate_value(&val, &vars).unwrap();
        assert_eq!(out["cmd"], json!("tp alice 12 64 0"));
        assert_eq!(out["exact"], json!(12));
    }
}
