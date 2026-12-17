//! A closed grammar: never infer a read from an SQL prefix alone.

/// Return the operation and normalized table for one literal statement.
/// Unsupported input yields `db.unknown` without SQL or parameter data.
pub fn classify_sql(sql: &str) -> (String, Option<String>) {
    match classify(sql) {
        Some((operation, table)) => (operation.to_owned(), Some(table)),
        None => ("db.unknown".to_owned(), None),
    }
}

pub(super) fn classify(sql: &str) -> Option<(&'static str, String)> {
    let sql = sql.trim();
    let sql = sql.strip_suffix(';').unwrap_or(sql);
    if !sql.is_ascii() || sql.contains("--") || sql.contains("/*") {
        return None;
    }
    let normalized = sql.to_ascii_lowercase();
    let mut p = Parser(&normalized);
    let verb = p.word()?;
    match verb {
        "select" => {
            if !p.take("*") {
                p.list(|p| p.word().map(|_| ()))?;
            }
            p.expect("from")?;
        }
        "delete" => p.expect("from")?,
        "insert" => p.expect("into")?,
        "update" => (),
        _ => return None,
    }
    let mut table = p.word()?.to_owned();
    if p.take(".") {
        table.push('.');
        table.push_str(p.word()?);
    }
    if verb == "insert" {
        let columns = if p.take("(") {
            let count = p.list(|p| p.word().map(|_| ()))?;
            p.expect(")")?;
            Some(count)
        } else {
            None
        };
        p.expect("values")?;
        p.expect("(")?;
        let values = p.list(Parser::scalar)?;
        if columns.is_some_and(|count| count != values) {
            return None;
        }
        p.expect(")")?;
    } else {
        if verb == "update" {
            p.expect("set")?;
            p.list(|p| {
                p.word()?;
                p.expect("=")?;
                p.scalar()
            })?;
        }
        if p.take("where") {
            loop {
                p.word()?;
                if p.take("is") {
                    p.take("not");
                    p.expect("null")?;
                } else {
                    ["!=", "<>", "<=", ">=", "=", "<", ">"]
                        .iter()
                        .find(|op| p.take(op))?;
                    p.scalar()?;
                }
                if !p.take("and") && !p.take("or") {
                    break;
                }
            }
        }
    }
    let op = if verb == "select" {
        "db.read"
    } else {
        "db.write"
    };
    p.0.trim().is_empty().then_some((op, table))
}

struct Parser<'a>(&'a str);

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

impl<'a> Parser<'a> {
    fn take(&mut self, token: &str) -> bool {
        let Some(rest) = self.0.trim_start().strip_prefix(token) else {
            return false;
        };
        if token.ends_with(word_char) && rest.starts_with(word_char) {
            return false;
        }
        self.0 = rest;
        true
    }

    fn expect(&mut self, token: &str) -> Option<()> {
        self.take(token).then_some(())
    }

    fn word(&mut self) -> Option<&'a str> {
        let input = self.0.trim_start();
        if !input.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            return None;
        }
        self.0 = input.trim_start_matches(word_char);
        Some(&input[..input.len() - self.0.len()])
    }

    fn list(&mut self, item: impl Fn(&mut Self) -> Option<()>) -> Option<usize> {
        let mut count = 0;
        loop {
            item(self)?;
            count += 1;
            if !self.take(",") {
                return Some(count);
            }
        }
    }

    fn digits(&mut self) -> Option<()> {
        let rest = self.0.trim_start_matches(|c: char| c.is_ascii_digit());
        (rest.len() < self.0.len()).then_some(())?;
        self.0 = rest;
        Some(())
    }

    fn scalar(&mut self) -> Option<()> {
        if ["%s", "true", "false", "null"].iter().any(|s| self.take(s)) {
            return Some(());
        }
        let pyformat = self.take("%(");
        if pyformat || self.take(":") {
            (!self.0.starts_with(char::is_whitespace)).then_some(())?;
            self.word()?;
            if pyformat {
                self.0 = self.0.strip_prefix(")s")?;
            }
        } else if self.take("?") {
            // SQLite also supports numbered positional parameters.
            self.0 = self.0.trim_start_matches(|c: char| c.is_ascii_digit());
        } else if self.take("$") {
            self.digits()?;
        } else {
            self.0 = self.0.trim_start();
            if !self.take("-") {
                self.take("+");
            }
            self.digits()?;
            if let Some(fraction) = self.0.strip_prefix('.') {
                self.0 = fraction;
                self.digits()?;
            }
        }
        (!self.0.starts_with(word_char)).then_some(())
    }
}
