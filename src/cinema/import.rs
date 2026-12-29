//! Импорт без копирования. Номер из имени файла приоритетнее выбранного
//! пользователем сезона. Не угадываем между двумя версиями одной серии.
use super::{Number, Title};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "m4v", "ts", "mts", "m2ts", "flv", "wmv", "mpg", "mpeg",
    "mxf",
];
pub fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}
pub fn local(name: &str, root: &Path, series: bool) -> Title {
    let key = std::path::absolute(root).unwrap_or_else(|_| root.to_owned());
    let hash = Sha256::digest(format!(
        "{}\0{series}",
        key.to_string_lossy().to_lowercase()
    ));
    Title {
        id: format!("local-{hash:x}"),
        name: name.trim().to_owned(),
        series,
        ..Default::default()
    }
}

fn parse(name: &str, parent: &str, season: u16) -> Option<Number> {
    static BOTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?ix)
        (?:s(?:eason)?|сезон)[\s._-]*([0-9]{1,3})[\s._-]*(?:e(?:p(?:isode)?)?|серия|эпизод)[\s._-]*([0-9]{1,4})(?:\b|_)
        |(?:^|[^\d])([0-9]{1,2})\s*[xх]\s*([0-9]{1,3})\b
        |(?:^|\D)([0-9]{1,3})[\s._-]*сезон[\s._-]*([0-9]{1,4})[\s._-]*(?:серия|эпизод)
        ").unwrap()
    });
    static SEASON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(?:^|[\s._/-])(?:(?:season|сезон|s)[ ._-]*(\d{1,3})\b|(\d{1,3})[ ._-]*сезон)",
        )
        .unwrap()
    });
    static EP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[ ._\[\(-])(?:(?:e(?:p(?:isode)?)?|серия|эпизод)[ ._-]*([0-9]{1,4})\b|([0-9]{1,4})[ ._-]*(?:серия|эпизод))").unwrap()
    });
    static SIMPLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:\[?\s*)?([0-9]{1,4})(?:v[0-9])?(?:$|[ ._\]\)-])|(?:\s-\s|\[)([0-9]{1,4})(?:v[0-9])?(?:$|[ ._\]\)-])|[ ._]([0-9]{1,3})$").unwrap()
    });
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:e|серия\s*)[0-9]{1,4}\s*(?:-\s*e?|e)[0-9]{1,4}").unwrap()
    });
    // В одном файле несколько серий. Автопривязка здесь показала бы неверную.
    if GROUP.is_match(name) {
        return None;
    }
    let pair = |c: regex::Captures<'_>| -> Option<u16> {
        c.iter().skip(1).flatten().next()?.as_str().parse().ok()
    };
    let n = if let Some(c) = BOTH.captures(name) {
        let mut nums = c
            .iter()
            .skip(1)
            .flatten()
            .map(|m| m.as_str().parse::<u16>().ok());
        Number {
            season: nums.next()??,
            episode: nums.next()??,
        }
    } else {
        let season = SEASON.captures(parent).and_then(pair).unwrap_or(season);
        let episode = if let Some(c) = EP.captures(name) {
            pair(c)?
        } else {
            let number = SIMPLE.captures(name).and_then(pair)?;
            if matches!(number, 480 | 720 | 1080 | 1900..=2099 | 2160 | 4320) {
                return None;
            }
            number
        };
        Number { season, episode }
    };
    (n.episode > 0).then_some(n)
}

#[derive(Default)]
pub struct Batch {
    pub files: Vec<(Number, String)>,
    pub ambiguous: usize,
    pub skipped: usize,
    pub limited: bool,
}
impl Batch {
    pub fn from_files(paths: Vec<PathBuf>, season: u16) -> Self {
        let mut b = Self::default();
        let mut candidates = BTreeMap::<Number, Vec<String>>::new();
        for path in paths {
            if !supported(&path) {
                continue;
            }
            let parent = path
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let Some(number) = parse(name, parent, season) else {
                b.skipped += 1;
                continue;
            };
            candidates
                .entry(number)
                .or_default()
                .push(path.to_string_lossy().into_owned());
        }
        for (number, mut files) in candidates {
            files.sort();
            files.dedup();
            if files.len() != 1 {
                b.ambiguous += 1;
                continue;
            }
            b.files.push((number, files.pop().unwrap()));
        }
        b
    }
    pub fn scan(root: &Path, season: u16) -> Result<Self, String> {
        let mut files = Vec::new();
        let mut stack = vec![(root.to_owned(), 0)];
        let mut visited = 0;
        let mut errors = 0;
        'folders: while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                if depth == 0 {
                    return Err(crate::t("Не удалось открыть папку. Проверь доступ к ней.").into());
                }
                errors += 1;
                continue;
            };
            for entry in entries {
                visited += 1;
                if visited > 10000 {
                    break 'folders;
                }
                let Ok(entry) = entry else {
                    errors += 1;
                    continue;
                };
                let Ok(ty) = entry.file_type() else {
                    errors += 1;
                    continue;
                };
                if ty.is_symlink() {
                    continue;
                }
                if ty.is_dir() && depth < 2 {
                    stack.push((entry.path(), depth + 1))
                } else if ty.is_file() && supported(&entry.path()) {
                    files.push(entry.path())
                }
            }
        }
        let mut b = Self::from_files(files, season);
        b.skipped += errors;
        b.limited = visited > 10000;
        Ok(b)
    }
    pub fn apply(self, title: &mut Title) -> usize {
        let mut added = 0;
        for (n, path) in self.files {
            if !title.series || title.get(n).is_some_and(|e| e.connected()) {
                continue;
            }
            title.ensure(n).connect(path);
            added += 1;
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural_numbers() {
        for (name, parent, s, e) in [
            ("Show.S02E03.1080p", "", 2, 3),
            ("Название 2x09", "", 2, 9),
            ("Сезон 3. Серия 4", "", 3, 4),
            ("2 сезон 1 серия", "", 2, 1),
            ("05. Завязка", "Сезон 2", 2, 5),
            ("Эпизод 1130", "Season 4", 4, 1130),
            ("[Anime] Title - 03 [1080p]", "", 5, 3),
            ("Название [04]", "", 5, 4),
            ("S00E12", "", 0, 12),
            ("02", "", 5, 2),
        ] {
            assert_eq!(
                parse(name, parent, 5),
                Some(Number {
                    season: s,
                    episode: e
                }),
                "{name}"
            );
        }
        for name in [
            "Фильм (2020)",
            "Trailer.1080p",
            "1920x1080",
            "00",
            "S01E01-E02",
            "2024",
            "Show 720",
        ] {
            assert_eq!(parse(name, "", 1), None, "{name}");
        }
    }
    #[test]
    fn keep_existing_and_skip_duplicates() {
        let files = [
            "S01E01.mkv",
            "s01e02.mp4",
            "2 серия.mkv",
            "S01E10.mp4",
            "3.ass",
            "bonus.mkv",
        ]
        .map(PathBuf::from);
        let b = Batch::from_files(files.to_vec(), 1);
        assert_eq!((b.ambiguous, b.skipped, b.files.len()), (1, 1, 2));
        let mut t = Title {
            series: true,
            ..Default::default()
        };
        t.ensure(Number::FIRST).connect("user.mkv".into());
        assert_eq!(b.apply(&mut t), 1);
        assert_eq!(t.episodes[0].source, "user.mkv");
        assert_eq!(t.episodes[1].number.episode, 10);
    }
}
