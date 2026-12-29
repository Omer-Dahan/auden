//! The command line: which registry and which book the app opens.

use std::path::PathBuf;

/// Where the data comes from: the `--db` and `--book` of the command line.
pub struct Source {
    pub db: PathBuf,
    pub book: Option<String>,
}

impl Source {
    /// The flags win over `AUDEN_DB` and `AUDEN_BOOK`; the registry defaults to the CLI's.
    pub fn parse(
        args: impl IntoIterator<Item = String>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let (mut db, mut book) = (env("AUDEN_DB"), env("AUDEN_BOOK"));
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((flag, value)) => (flag, Some(value.to_owned())),
                None => (arg.as_str(), None),
            };
            let slot = match flag {
                "--db" => &mut db,
                "--book" => &mut book,
                _ => return Err(format!("אפשרות לא מוכרת: {arg}")),
            };
            match inline.or_else(|| args.next()) {
                Some(value) => *slot = Some(value),
                None => return Err(format!("חסר ערך אחרי {flag}")),
            }
        }
        Ok(Source {
            db: db
                .filter(|v| !v.is_empty())
                .map_or("auden.db".into(), PathBuf::from),
            book: book.filter(|v| !v.is_empty()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_win_over_the_environment() {
        let env = |name: &str| Some(format!("env-{name}"));
        let args = ["--db", "a.db", "--book=5"].map(String::from);
        let source = Source::parse(args, env).unwrap();
        assert_eq!(source.db, PathBuf::from("a.db"));
        assert_eq!(source.book.as_deref(), Some("5"));
        let source = Source::parse([], |_| None).unwrap();
        assert_eq!(source.db, PathBuf::from("auden.db"));
        assert!(Source::parse(["--book".to_owned()], |_| None).is_err());
    }
}
