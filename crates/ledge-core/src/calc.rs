#[derive(Debug, Clone, PartialEq)]
pub struct MathEvalResult {
    pub value: f64,
    pub formatted: String,
    pub grouped: Option<String>,
    pub hex: Option<String>,
    pub binary: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

fn normalize_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '（' => out.push('('),
            '）' => out.push(')'),
            '＋' => out.push('+'),
            '－' | '−' | '—' => out.push('-'),
            '×' | '＊' => out.push('*'),
            '÷' | '／' => out.push('/'),
            '％' => out.push('%'),
            '，' => out.push(','),
            '＾' => out.push('^'),
            '　' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let norm = normalize_input(input);
    let bytes = norm.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Hex / binary / octal integer literals: 0x.., 0b.., 0o..
        if b == b'0' && i + 2 < len && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        {
            let radix = match bytes[i + 1] {
                b'x' | b'X' => 16,
                b'b' | b'B' => 2,
                _ => 8,
            };
            i += 2;
            let start = i;
            let mut clean = String::new();
            while i < len {
                let c = bytes[i];
                if c == b'_' {
                    i += 1;
                    continue;
                }
                if (c as char).is_digit(radix) {
                    clean.push(c as char);
                    i += 1;
                } else {
                    break;
                }
            }
            if clean.is_empty() || i == start {
                return Err("进制字面量缺少数字".into());
            }
            let val = u64::from_str_radix(&clean, radix)
                .map_err(|_| "整数超出范围".to_string())?;
            tokens.push(Token::Num(val as f64));
            continue;
        }

        // Decimal / scientific numbers (with optional thousands commas like 1,000,000.50)
        if b.is_ascii_digit() || (b == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
            let mut num_str = String::new();
            let mut seen_dot = false;
            while i < len {
                let c = bytes[i];
                if c.is_ascii_digit() {
                    num_str.push(c as char);
                    i += 1;
                } else if c == b'_' {
                    i += 1;
                } else if c == b',' && !seen_dot {
                    // Only treat comma as thousands separator when followed by 3 digits (not function arg sep!)
                    if i + 3 < len
                        && bytes[i + 1].is_ascii_digit()
                        && bytes[i + 2].is_ascii_digit()
                        && bytes[i + 3].is_ascii_digit()
                        && (i + 4 >= len || !bytes[i + 4].is_ascii_digit())
                    {
                        i += 1;
                    } else {
                        break;
                    }
                } else if c == b'.' && !seen_dot {
                    seen_dot = true;
                    num_str.push('.');
                    i += 1;
                } else {
                    break;
                }
            }
            // Optional scientific exponent e.g. 1e6, 2.5e-3
            if i < len && matches!(bytes[i], b'e' | b'E') {
                let save = i;
                let mut exp_s = String::from("e");
                i += 1;
                if i < len && matches!(bytes[i], b'+' | b'-') {
                    exp_s.push(bytes[i] as char);
                    i += 1;
                }
                let digits_start = i;
                while i < len && bytes[i].is_ascii_digit() {
                    exp_s.push(bytes[i] as char);
                    i += 1;
                }
                if i > digits_start {
                    num_str.push_str(&exp_s);
                } else {
                    i = save;
                }
            }
            let val: f64 = num_str
                .parse()
                .map_err(|_| format!("无效数字: {}", num_str))?;
            tokens.push(Token::Num(val));
            continue;
        }

        // Identifiers (constants / functions)
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Token::Ident(norm[start..i].to_ascii_lowercase()));
            continue;
        }

        match b {
            b'+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            b'-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            b'*' => {
                if i + 1 < len && bytes[i + 1] == b'*' {
                    tokens.push(Token::Caret);
                    i += 2;
                } else {
                    tokens.push(Token::Star);
                    i += 1;
                }
            }
            b'/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            b'%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            b'^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            b',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            _ => {
                let ch = norm[i..].chars().next().unwrap_or('?');
                return Err(format!("不支持的字符 '{}'", ch));
            }
        }
    }

    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_expr(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_term()?;
        while let Some(tok) = self.peek() {
            match tok {
                Token::Plus => {
                    self.next();
                    lhs += self.parse_term()?;
                }
                Token::Minus => {
                    self.next();
                    lhs -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_power()?;
        while let Some(tok) = self.peek() {
            match tok {
                Token::Star => {
                    self.next();
                    lhs *= self.parse_power()?;
                }
                Token::Slash => {
                    self.next();
                    let rhs = self.parse_power()?;
                    if rhs == 0.0 {
                        return Err("除数不能为 0".into());
                    }
                    lhs /= rhs;
                }
                Token::Percent => {
                    // Distinguish binary modulo (`10 % 3`) vs postfix percent (`200 * 15%`)
                    // Note: postfix percent is already consumed in `parse_postfix` when not followed by a value.
                    self.next();
                    let rhs = self.parse_power()?;
                    if rhs == 0.0 {
                        return Err("取模除数不能为 0".into());
                    }
                    lhs %= rhs;
                }
                // Implicit multiplication: `2(3+4)` or `2pi` or `(1+2)(3+4)`
                Token::LParen | Token::Ident(_) => {
                    lhs *= self.parse_power()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_power(&mut self) -> Result<f64, String> {
        let base = self.parse_unary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let exp = self.parse_power()?;
            Ok(base.powf(exp))
        } else {
            Ok(base)
        }
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(Token::Plus) => {
                self.next();
                self.parse_unary()
            }
            Some(Token::Minus) => {
                self.next();
                Ok(-self.parse_unary()?)
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<f64, String> {
        let mut val = self.parse_primary()?;
        // Treat `%` as postfix percentage (/ 100) when at end or followed by an operator / `)` / `,`
        while matches!(self.peek(), Some(Token::Percent)) {
            let next_after = self.tokens.get(self.pos + 1);
            let is_postfix = matches!(
                next_after,
                None
                    | Some(Token::Plus)
                    | Some(Token::Minus)
                    | Some(Token::Star)
                    | Some(Token::Slash)
                    | Some(Token::Caret)
                    | Some(Token::RParen)
                    | Some(Token::Comma)
                    | Some(Token::Percent)
            );
            if is_postfix {
                self.next();
                val /= 100.0;
            } else {
                break;
            }
        }
        Ok(val)
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        match self.next() {
            Some(Token::Num(v)) => Ok(v),
            Some(Token::LParen) => {
                let v = self.parse_expr()?;
                match self.next() {
                    Some(Token::RParen) => Ok(v),
                    _ => Err("缺少右括号 ')'".into()),
                }
            }
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if !matches!(self.next(), Some(Token::RParen)) {
                        return Err(format!("函数 {}() 缺少右括号", name));
                    }
                    eval_func(&name, &args)
                } else {
                    match name.as_str() {
                        "pi" => Ok(std::f64::consts::PI),
                        "e" => Ok(std::f64::consts::E),
                        _ => Err(format!("未知常量或函数 '{}'", name)),
                    }
                }
            }
            Some(_) => Err("表达式语法不完整".into()),
            None => Err("表达式不完整".into()),
        }
    }
}

fn eval_func(name: &str, args: &[f64]) -> Result<f64, String> {
    let need1 = |n: &str| -> Result<f64, String> {
        if args.len() != 1 {
            return Err(format!("{}() 需要 1 个参数", n));
        }
        Ok(args[0])
    };
    match name {
        "sqrt" => {
            let x = need1("sqrt")?;
            if x < 0.0 {
                return Err("sqrt() 参数不能为负数".into());
            }
            Ok(x.sqrt())
        }
        "abs" => Ok(need1("abs")?.abs()),
        "round" => Ok(need1("round")?.round()),
        "floor" => Ok(need1("floor")?.floor()),
        "ceil" => Ok(need1("ceil")?.ceil()),
        "ln" => {
            let x = need1("ln")?;
            if x <= 0.0 {
                return Err("ln() 参数必须大于 0".into());
            }
            Ok(x.ln())
        }
        "log" | "log10" => {
            let x = need1(name)?;
            if x <= 0.0 {
                return Err(format!("{}() 参数必须大于 0", name));
            }
            Ok(x.log10())
        }
        "log2" => {
            let x = need1("log2")?;
            if x <= 0.0 {
                return Err("log2() 参数必须大于 0".into());
            }
            Ok(x.log2())
        }
        "sin" => Ok(need1("sin")?.sin()),
        "cos" => Ok(need1("cos")?.cos()),
        "tan" => Ok(need1("tan")?.tan()),
        "pow" => {
            if args.len() != 2 {
                return Err("pow(a, b) 需要 2 个参数".into());
            }
            Ok(args[0].powf(args[1]))
        }
        "min" => {
            if args.is_empty() {
                return Err("min() 至少需要 1 个参数".into());
            }
            Ok(args.iter().copied().fold(f64::INFINITY, f64::min))
        }
        "max" => {
            if args.is_empty() {
                return Err("max() 至少需要 1 个参数".into());
            }
            Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        }
        _ => Err(format!("不支持的函数 '{}()'", name)),
    }
}

fn format_clean_number(v: f64) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    if v.abs() < 1e15 && (v.round() - v).abs() < 1e-11 {
        return format!("{}", v.round() as i64);
    }
    if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 1e-9) {
        return format!("{:.6e}", v);
    }
    // Format to 10 decimal places and trim trailing zeros to eliminate IEEE-754 0.30000000000000004 noise
    let raw = format!("{:.10}", v);
    let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn format_grouped_number(clean: &str) -> Option<String> {
    if clean.contains('e') || clean.contains('E') {
        return None;
    }
    let (neg, rest) = match clean.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, clean),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    if int_part.len() < 5 {
        return None;
    }
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3 + 2);
    if neg {
        grouped.push('-');
    }
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (int_part.len() - idx) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if let Some(f) = frac_part {
        grouped.push('.');
        grouped.push_str(f);
    }
    Some(grouped)
}

/// Evaluates a math expression (pure Rust, zero dependencies) for the command palette `=` mode.
pub fn eval_math_expr(input: &str) -> Result<MathEvalResult, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("请输入算式，例如 1024 * 768".into());
    }
    let tokens = tokenize(trimmed)?;
    if tokens.is_empty() {
        return Err("请输入算式".into());
    }
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
    };
    let val = parser.parse_expr()?;
    if parser.pos < tokens.len() {
        return Err("表达式存在多余符号".into());
    }
    if !val.is_finite() {
        return Err("计算结果超出有效数值范围".into());
    }

    let formatted = format_clean_number(val);
    let grouped = format_grouped_number(&formatted);
    let exact_u64 = if val >= 0.0 && val <= 9_007_199_254_740_991.0 && (val.round() - val).abs() < 1e-11
    {
        Some(val.round() as u64)
    } else {
        None
    };
    let hex = exact_u64.map(|n| format!("0x{:X}", n));
    let binary = exact_u64.filter(|&n| n <= 65_535).map(|n| format!("0b{:b}", n));

    Ok(MathEvalResult {
        value: val,
        formatted,
        grouped,
        hex,
        binary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_precedence_and_float_cleanliness() {
        assert_eq!(eval_math_expr("1024 * 768").unwrap().formatted, "786432");
        assert_eq!(
            eval_math_expr("1024 * 768").unwrap().grouped.as_deref(),
            Some("786,432")
        );
        assert_eq!(
            eval_math_expr("1024 * 768").unwrap().hex.as_deref(),
            Some("0xC0000")
        );
        assert_eq!(eval_math_expr("0.1 + 0.2").unwrap().formatted, "0.3");
        assert_eq!(eval_math_expr("2^10").unwrap().formatted, "1024");
        assert_eq!(eval_math_expr("2**3**2").unwrap().formatted, "512");
        assert_eq!(eval_math_expr("2(3 + 4)").unwrap().formatted, "14");
        assert_eq!(eval_math_expr("200 * 15%").unwrap().formatted, "30");
        assert_eq!(eval_math_expr("10 % 3").unwrap().formatted, "1");
    }

    #[test]
    fn evaluates_radices_functions_and_fullwidth_chinese_ops() {
        assert_eq!(eval_math_expr("0xff + 0b1010").unwrap().formatted, "265");
        assert_eq!(
            eval_math_expr("sqrt(144) + pow(2, 5)").unwrap().formatted,
            "44"
        );
        assert_eq!(
            eval_math_expr("max(10, 42, 7) - min(3, 9)").unwrap().formatted,
            "39"
        );
        assert_eq!(
            eval_math_expr("（1,000＋500）× 2 ÷ 3").unwrap().formatted,
            "1000"
        );
        assert!(eval_math_expr("10 / 0").is_err());
    }
}
