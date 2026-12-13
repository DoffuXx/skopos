use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub struct Tailer {
    path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
}

impl Tailer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offset: 0,
            partial: Vec::new(),
        }
    }

    // Returns only complete lines; a half-written trailing line waits for the next poll.
    pub fn poll(&mut self) -> std::io::Result<Vec<String>> {
        let mut file = File::open(&self.path)?;
        let len = file.metadata()?.len();
        if len < self.offset {
            self.offset = 0;
            self.partial.clear();
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        self.offset += buf.len() as u64;
        self.partial.extend(buf);

        let mut lines = Vec::new();
        while let Some(i) = self.partial.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=i).collect();
            lines.push(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
        }
        Ok(lines)
    }
}

pub struct LiveOutput {
    pub text: String,
    pub age: Option<Duration>,
}

// Last `max` bytes of a growing file; the cut-off first line is dropped so no half line shows.
pub fn read_tail(path: &Path, max: u64) -> std::io::Result<LiveOutput> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let cut = meta.len() > max;
    if cut {
        file.seek(SeekFrom::Start(meta.len() - max))?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if cut {
        text = text
            .split_once('\n')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default();
    }
    let age = meta.modified().ok().and_then(|m| m.elapsed().ok());
    Ok(LiveOutput { text, age })
}

pub fn newest_session() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("HOME")?).join(".claude/projects");
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for project in fs::read_dir(root).ok()?.flatten() {
        let Ok(files) = fs::read_dir(project.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Ok(modified) = file.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if best.as_ref().is_none_or(|(t, _)| modified > *t) {
                best = Some((modified, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::{Tailer, read_tail};
    use std::{fs::OpenOptions, io::Write};

    #[test]
    fn read_tail_drops_partial_first_line() {
        let path = std::env::temp_dir().join(format!("ai-watch-tail-{}.out", std::process::id()));
        std::fs::write(&path, "aaaa\nbbbb\ncccc\n").unwrap();
        assert_eq!(read_tail(&path, 7).unwrap().text, "cccc\n");
        assert_eq!(read_tail(&path, 100).unwrap().text, "aaaa\nbbbb\ncccc\n");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn yields_only_complete_lines() {
        let path = std::env::temp_dir().join(format!("ai-watch-test-{}.jsonl", std::process::id()));
        std::fs::write(&path, "a\nb").unwrap();
        let mut t = Tailer::new(path.clone());
        assert_eq!(t.poll().unwrap(), vec!["a"]);
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"c\nd\n")
            .unwrap();
        assert_eq!(t.poll().unwrap(), vec!["bc", "d"]);
        std::fs::remove_file(path).ok();
    }
}
