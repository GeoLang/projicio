pub(super) struct TableColumn {
    pub(super) name: String,
    pub(super) is_rowid_alias: bool,
}

struct Token {
    text: String,
    quoted: bool,
}

impl Token {
    fn is_bare(&self, text: &str) -> bool {
        !self.quoted && self.text.eq_ignore_ascii_case(text)
    }
}

fn is_word_character(character: char) -> bool {
    // sqlite takes every non-ASCII character as part of an identifier
    character.is_ascii_alphanumeric()
        || character == '_'
        || character == '$'
        || !character.is_ascii()
}

fn tokens(sql: &str) -> Result<Vec<Token>, String> {
    let characters: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        let next = characters.get(index + 1).copied();
        if character.is_whitespace() {
            index += 1;
        } else if character == '-' && next == Some('-') {
            while index < characters.len() && characters[index] != '\n' {
                index += 1;
            }
        } else if character == '/' && next == Some('*') {
            index += 2;
            while index < characters.len()
                && !(characters[index - 1] == '*' && characters[index] == '/')
            {
                index += 1;
            }
            index += 1;
        } else if let Some(closing) = match character {
            '"' | '`' | '\'' => Some(character),
            '[' => Some(']'),
            _ => None,
        } {
            let mut text = String::new();
            index += 1;
            loop {
                let quoted = *characters
                    .get(index)
                    .ok_or_else(|| format!("unclosed {character} in {sql}"))?;
                index += 1;
                if quoted != closing {
                    text.push(quoted);
                } else if closing != ']' && characters.get(index) == Some(&closing) {
                    // a doubled quote character inside quotes stands for one
                    text.push(closing);
                    index += 1;
                } else {
                    break;
                }
            }
            tokens.push(Token { text, quoted: true });
        } else if is_word_character(character) {
            let start = index;
            while index < characters.len() && is_word_character(characters[index]) {
                index += 1;
            }
            tokens.push(Token {
                text: characters[start..index].iter().collect(),
                quoted: false,
            });
        } else {
            tokens.push(Token {
                text: character.to_string(),
                quoted: false,
            });
            index += 1;
        }
    }
    Ok(tokens)
}

fn split_at_top_level_commas(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        if token.is_bare("(") {
            depth += 1;
        } else if token.is_bare(")") {
            depth = depth.saturating_sub(1);
        } else if token.is_bare(",") && depth == 0 {
            parts.push(&tokens[start..index]);
            start = index + 1;
        }
    }
    parts.push(&tokens[start..]);
    parts
}

fn top_level(tokens: &[Token]) -> Vec<&Token> {
    let mut depth = 0usize;
    let mut outside = Vec::new();
    for token in tokens {
        if token.is_bare("(") {
            depth += 1;
        } else if token.is_bare(")") {
            depth = depth.saturating_sub(1);
        } else if depth == 0 {
            outside.push(token);
        }
    }
    outside
}

const TABLE_CONSTRAINTS: [&str; 5] = ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"];
const COLUMN_CONSTRAINTS: [&str; 11] = [
    "CONSTRAINT",
    "PRIMARY",
    "NOT",
    "NULL",
    "UNIQUE",
    "CHECK",
    "DEFAULT",
    "COLLATE",
    "REFERENCES",
    "GENERATED",
    "AS",
];

struct ColumnDefinition {
    name: String,
    declared_integer: bool,
    is_integer_primary_key: bool,
}

fn column_definition(definition: &[Token]) -> Result<ColumnDefinition, String> {
    let name = definition[0].text.clone();
    let rest = &definition[1..];
    let type_length = rest
        .iter()
        .position(|token| {
            COLUMN_CONSTRAINTS
                .iter()
                .any(|keyword| token.is_bare(keyword))
        })
        .unwrap_or(rest.len());
    let constraints = top_level(&rest[type_length..]);
    if constraints
        .iter()
        .any(|token| token.is_bare("GENERATED") || token.is_bare("AS"))
    {
        return Err(format!(
            "column {name} is generated, and generated columns are not read"
        ));
    }
    // lang_createtable.html: only a declared type of exactly INTEGER makes a primary key the rowid, and a column's PRIMARY KEY DESC never does
    let declared_integer = type_length == 1 && rest[0].is_bare("INTEGER");
    let primary_key = constraints
        .iter()
        .position(|token| token.is_bare("PRIMARY"));
    let descending = primary_key
        .and_then(|position| constraints.get(position + 2))
        .is_some_and(|token| token.is_bare("DESC"));
    Ok(ColumnDefinition {
        name,
        declared_integer,
        is_integer_primary_key: declared_integer && primary_key.is_some() && !descending,
    })
}

fn table_primary_key(constraint: &[Token]) -> Option<Vec<&str>> {
    let primary = constraint
        .iter()
        .position(|token| token.is_bare("PRIMARY"))?;
    let open = primary
        + constraint[primary..]
            .iter()
            .position(|token| token.is_bare("("))?;
    let close = open
        + constraint[open..]
            .iter()
            .position(|token| token.is_bare(")"))?;
    Some(
        split_at_top_level_commas(&constraint[open + 1..close])
            .into_iter()
            .filter_map(|column| column.first().map(|token| token.text.as_str()))
            .collect(),
    )
}

pub(super) fn table_columns(sql: &str) -> Result<Vec<TableColumn>, String> {
    // the column names PRAGMA table_info lists for the CREATE TABLE statement sqlite_schema stores
    let tokens = tokens(sql)?;
    let open = tokens
        .iter()
        .position(|token| token.is_bare("("))
        .ok_or_else(|| format!("no column list in {sql}"))?;
    let mut depth = 0usize;
    let close = tokens[open + 1..]
        .iter()
        .position(|token| {
            if token.is_bare("(") {
                depth += 1;
            } else if token.is_bare(")") {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        })
        .map(|position| open + 1 + position)
        .ok_or_else(|| format!("unclosed column list in {sql}"))?;
    if tokens[close + 1..]
        .iter()
        .any(|token| token.is_bare("WITHOUT"))
    {
        return Err(
            "it is a WITHOUT ROWID table, stored as an index b-tree, which is not read".into(),
        );
    }
    let mut columns = Vec::new();
    let mut table_key = None;
    for definition in split_at_top_level_commas(&tokens[open + 1..close]) {
        let first = definition
            .first()
            .ok_or_else(|| format!("empty column definition in {sql}"))?;
        if TABLE_CONSTRAINTS
            .iter()
            .any(|keyword| first.is_bare(keyword))
        {
            table_key = table_primary_key(definition).or(table_key);
        } else {
            columns.push(column_definition(definition)?);
        }
    }
    // lang_createtable.html: a table constraint PRIMARY KEY on one column of declared type INTEGER makes it the rowid, DESC or not
    let table_key_column = match table_key.as_deref() {
        Some([name]) => Some(*name),
        _ => None,
    };
    Ok(columns
        .into_iter()
        .map(|column| TableColumn {
            is_rowid_alias: column.is_integer_primary_key
                || (column.declared_integer
                    && table_key_column
                        .is_some_and(|name| name.eq_ignore_ascii_case(&column.name))),
            name: column.name,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(sql: &str) -> Vec<(String, bool)> {
        table_columns(sql)
            .unwrap()
            .into_iter()
            .map(|column| (column.name, column.is_rowid_alias))
            .collect()
    }

    fn named(columns: &[(&str, bool)]) -> Vec<(String, bool)> {
        columns
            .iter()
            .map(|(name, is_rowid_alias)| (name.to_string(), *is_rowid_alias))
            .collect()
    }

    #[test]
    fn column_names_and_rowid_aliases_follow_sqlite() {
        // the vertices table of PROJ's tinshift_simplified_n60_n2000.gpkg
        assert_eq!(
            columns(
                r#"CREATE TABLE "vertices" ( "fid" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, "geom" POINT NOT NULL, "source_z" REAL NOT NULL, "target_z" REAL NOT NULL)"#
            ),
            named(&[
                ("fid", true),
                ("geom", false),
                ("source_z", false),
                ("target_z", false)
            ])
        );
        assert_eq!(
            columns("CREATE TABLE t(x INTEGER PRIMARY KEY DESC, [y z] TEXT DEFAULT 'a,b')"),
            named(&[("x", false), ("y z", false)])
        );
        assert_eq!(
            columns(
                "CREATE TABLE t(x INTEGER, `y` CHECK (CAST(y AS TEXT) <> ''), PRIMARY KEY(x DESC))"
            ),
            named(&[("x", true), ("y", false)])
        );
        assert_eq!(
            columns("CREATE TABLE t(x INT PRIMARY KEY, y) -- x is an ordinary column"),
            named(&[("x", false), ("y", false)])
        );
    }

    #[test]
    fn tables_stored_otherwise_are_refused() {
        assert!(table_columns("CREATE TABLE t(x INTEGER PRIMARY KEY, y) WITHOUT ROWID").is_err());
        assert!(table_columns("CREATE TABLE t(x, y GENERATED ALWAYS AS (x * 2))").is_err());
    }
}
