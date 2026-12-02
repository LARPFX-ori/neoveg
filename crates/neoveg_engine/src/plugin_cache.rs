//! Cache em disco das consultas de plug-ins OFX/VST3.
//!
//! Consultar um binário abre um subprocesso e pode levar dezenas de segundos
//! (pacotes com centenas de efeitos). O resultado fica guardado por binário,
//! junto com o tamanho e a data de modificação: na próxima abertura só se
//! consulta o que mudou. O arquivo é entrada hostil (§0.4): tamanho e número de
//! entradas limitados, e um arquivo ilegível é tratado como cache vazio.

use crate::plugin_host::{OfxPluginInfo, Vst3ClassInfo};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Maior arquivo de cache lido.
const MAX_CACHE_BYTES: u64 = 32 * 1024 * 1024;
/// Máximo de binários guardados.
const MAX_ENTRIES: usize = 4096;
/// Versão do formato; outra versão é descartada.
const VERSION: u32 = 1;

/// Tamanho e data de modificação (segundos desde 1970) de um binário.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub size: u64,
    pub mtime: u64,
}

impl FileStamp {
    /// Carimbo atual do arquivo; `None` se ele não existe ou não pode ser lido.
    pub fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        Some(Self {
            size: meta.len(),
            mtime,
        })
    }
}

/// Resultado guardado da consulta de um binário.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CachedProbe {
    Ofx(Result<Vec<OfxPluginInfo>, String>),
    Vst3(Result<Vec<Vst3ClassInfo>, String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    binary: PathBuf,
    stamp: FileStamp,
    probe: CachedProbe,
}

/// Consultas guardadas, por binário.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeCache {
    version: u32,
    entries: Vec<Entry>,
}

impl ProbeCache {
    /// Lê o cache; ausente, grande demais, de outra versão ou ilegível = vazio.
    pub fn load(path: &Path) -> Self {
        let fits = std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_CACHE_BYTES);
        if !fits {
            return Self::default();
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(mut c) if c.version == VERSION => {
                c.entries.truncate(MAX_ENTRIES);
                c
            }
            _ => Self::default(),
        }
    }

    /// Grava o cache por cima do anterior (arquivo temporário + renomear).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut out = self.clone();
        out.version = VERSION;
        let json = serde_json::to_string(&out).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    /// Consulta guardada do binário, se o arquivo não mudou desde então.
    pub fn get(&self, binary: &Path, stamp: FileStamp) -> Option<&CachedProbe> {
        self.entries
            .iter()
            .find(|e| e.binary == binary && e.stamp == stamp)
            .map(|e| &e.probe)
    }

    /// Guarda (ou troca) a consulta de um binário.
    pub fn put(&mut self, binary: &Path, stamp: FileStamp, probe: CachedProbe) {
        self.entries.retain(|e| e.binary != binary);
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(Entry {
            binary: binary.to_path_buf(),
            stamp,
            probe,
        });
    }

    /// Esquece binários que não estão mais entre os encontrados.
    pub fn retain_binaries(&mut self, keep: &[PathBuf]) {
        self.entries.retain(|e| keep.contains(&e.binary));
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ofx(id: &str) -> CachedProbe {
        CachedProbe::Ofx(Ok(vec![OfxPluginInfo {
            identifier: id.to_string(),
            api: "OfxImageEffectPluginAPI".to_string(),
            api_version: 1,
            version_major: 1,
            version_minor: 0,
        }]))
    }

    #[test]
    fn a_cached_probe_is_reused_only_while_the_binary_is_unchanged() {
        let dir = std::env::temp_dir().join(format!("neoveg_plugin_cache_{}", std::process::id()));
        let file = dir.join("plugin_cache.json");
        let bin = PathBuf::from("C:/OFX/Fx.ofx");
        let stamp = FileStamp {
            size: 10,
            mtime: 20,
        };
        let mut c = ProbeCache::default();
        c.put(&bin, stamp, ofx("com.example.fx"));
        c.save(&file).unwrap();

        let back = ProbeCache::load(&file);
        assert_eq!(back.get(&bin, stamp), Some(&ofx("com.example.fx")));
        assert_eq!(
            back.get(
                &bin,
                FileStamp {
                    size: 11,
                    mtime: 20
                }
            ),
            None,
            "size changed"
        );
        assert_eq!(
            back.get(
                &bin,
                FileStamp {
                    size: 10,
                    mtime: 21
                }
            ),
            None,
            "date changed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_or_foreign_cache_file_is_read_as_empty() {
        let dir =
            std::env::temp_dir().join(format!("neoveg_plugin_cache_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plugin_cache.json");
        for text in [
            "",
            "{",
            "[1,2,3]",
            r#"{"version":99,"entries":[]}"#,
            "\u{0}\u{1}garbage",
        ] {
            std::fs::write(&file, text).unwrap();
            assert!(ProbeCache::load(&file).is_empty(), "{text:?}");
        }
        assert!(ProbeCache::load(&dir.join("missing.json")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn putting_a_binary_again_replaces_it_and_removed_binaries_are_forgotten() {
        let a = PathBuf::from("a.ofx");
        let b = PathBuf::from("b.vst3");
        let s = FileStamp { size: 1, mtime: 1 };
        let mut c = ProbeCache::default();
        c.put(&a, s, ofx("one"));
        c.put(&a, s, ofx("two"));
        c.put(&b, s, CachedProbe::Vst3(Err("falhou".into())));
        assert_eq!(c.len(), 2);
        assert_eq!(c.get(&a, s), Some(&ofx("two")));
        c.retain_binaries(std::slice::from_ref(&b));
        assert_eq!(c.get(&a, s), None);
        assert_eq!(c.len(), 1);
    }
}
