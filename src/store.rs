//! Polls as one JSON file each in $DATA_DIR/polls, kept in memory too.

use crate::model::Poll;
use std::collections::HashMap;
use std::path::PathBuf;

pub struct Store {
    dir: PathBuf,
    pub polls: HashMap<String, Poll>,
}

impl Store {
    pub fn open(data_dir: &str) -> std::io::Result<Self> {
        let dir = PathBuf::from(data_dir).join("polls");
        std::fs::create_dir_all(&dir)?;
        let mut polls = HashMap::new();
        for e in std::fs::read_dir(&dir)?.flatten() {
            let path = e.path();
            if path.extension().is_some_and(|x| x == "json") {
                match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<Poll>(&s).map_err(|e| e.to_string())) {
                    Ok(p) => {
                        polls.insert(p.code.clone(), p);
                    }
                    Err(e) => eprintln!("skipping {}: {e}", path.display()),
                }
            }
        }
        Ok(Store { dir, polls })
    }

    pub fn save(&self, code: &str) -> std::io::Result<()> {
        let Some(p) = self.polls.get(code) else { return Ok(()) };
        let tmp = self.dir.join(format!(".{code}.json.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(p)?)?;
        std::fs::rename(tmp, self.dir.join(format!("{code}.json")))
    }

    pub fn delete(&mut self, code: &str) -> std::io::Result<()> {
        self.polls.remove(code);
        match std::fs::remove_file(self.dir.join(format!("{code}.json"))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}
