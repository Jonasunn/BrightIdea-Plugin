//! BrightIdea's settings (saved screens, chosen network, sealed sign-in) in one JSON file,
//! `%APPDATA%\BrightIdea\stillingar.json`.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::PathBuf;

pub struct Store {
    file: PathBuf,
    map: Map<String, Value>,
}

impl Store {
    pub fn open() -> Store {
        let file = crate::data_dir(false).join("stillingar.json");
        let map = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok()).unwrap_or_default();
        Store { file, map }
    }

    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.map.get(key).and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    pub fn set<T: Serialize>(&mut self, key: &str, value: &T) {
        if let Ok(v) = serde_json::to_value(value) {
            self.map.insert(key.to_string(), v);
        }
    }

    /// Writes the file (through a temporary file, so it's never left half written).
    pub fn write(&self) {
        if let Some(d) = self.file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let Ok(text) = serde_json::to_string_pretty(&self.map) else { return };
        let tmp = self.file.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &self.file).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}
