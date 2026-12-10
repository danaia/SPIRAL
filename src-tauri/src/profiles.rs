use crate::{err, private_dir, save, Result, ROLES};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Cursor, Read},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zip::ZipArchive;

pub const RUST_VULKAN: &str = "rust-vulkan";
const ENGINE_PACK: &[u8] = include_bytes!("../../docs/SPIRAL-Qwen-Rust-Engine-Pack.zip");
const MAX_ARCHIVE: u64 = 2 * 1024 * 1024;
const MAX_FILE: u64 = 16 * 1024;
const MAX_PROFILE: usize = 128 * 1024;
const MAX_PROMPT: usize = 32 * 1024;
const SHARED: [&str; 4] = [
    "AGENTS.md",
    ".spiral/HANDOFF.md",
    ".spiral/MVP-ACCEPTANCE.md",
    ".spiral/SKILLS.md",
];
const ROLE_FILES: [&str; 3] = [
    ".spiral/roles/orchestrator.md",
    ".spiral/roles/builder.md",
    ".spiral/roles/tester.md",
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
struct Pack {
    profile: Profile,
    files: BTreeMap<String, String>,
}

fn engine_profile() -> Profile {
    Profile {
        id: RUST_VULKAN.into(),
        name: "Rust Vulkan 3D engine".into(),
    }
}

fn supported(path: &str) -> bool {
    SHARED.contains(&path)
        || ROLE_FILES.contains(&path)
        || path
            .strip_prefix(".spiral/skills/")
            .and_then(|path| path.strip_suffix("/SKILL.md"))
            .is_some_and(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
            })
}

fn read_pack(bytes: &[u8], profile: Profile) -> Result<Pack> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(err)?;
    if zip.len() > 256 {
        return Err("Profile ZIP contains too many entries.".into());
    }
    let mut files = BTreeMap::new();
    let mut total = 0;
    for index in 0..zip.len() {
        let file = zip.by_index(index).map_err(err)?;
        let path = file.name().trim_end_matches('/').to_owned();
        if file.enclosed_name().is_none()
            || file.is_symlink()
            || path.contains('\\')
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(format!("Invalid path in profile ZIP: {path}"));
        }
        if file.is_dir() || !supported(&path) {
            continue;
        }
        let mut content = String::new();
        file.take(MAX_FILE + 1)
            .read_to_string(&mut content)
            .map_err(|error| format!("Could not read profile document {path}: {error}"))?;
        if content.len() as u64 > MAX_FILE {
            return Err(format!("Profile document exceeds 16 KiB: {path}"));
        }
        total += content.len();
        if total > MAX_PROFILE {
            return Err("Profile documents exceed 128 KiB.".into());
        }
        if files.insert(path.clone(), content).is_some() {
            return Err(format!("Duplicate profile document: {path}"));
        }
    }
    if files
        .get("AGENTS.md")
        .is_none_or(|text| text.trim().is_empty())
    {
        return Err("Profile ZIP needs a nonempty AGENTS.md at its root.".into());
    }
    Ok(Pack { profile, files })
}

fn library(root: &Path) -> Result<Vec<Pack>> {
    match fs::read(root.join("profiles.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(err),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(err(error)),
    }
}

pub fn list(root: &Path) -> Result<Vec<Profile>> {
    Ok(std::iter::once(engine_profile())
        .chain(library(root)?.into_iter().map(|pack| pack.profile))
        .collect())
}

pub fn import(root: &Path, paths: Vec<PathBuf>) -> Result<Vec<Profile>> {
    let mut packs = library(root)?;
    let mut imported = Vec::new();
    for path in paths {
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or("Choose a ZIP file with a valid name.")?;
        let pack = (|| {
            if !path.is_file() {
                return Err("Choose a regular ZIP file.".into());
            }
            let mut bytes = Vec::new();
            fs::File::open(&path)
                .map_err(err)?
                .take(MAX_ARCHIVE + 1)
                .read_to_end(&mut bytes)
                .map_err(err)?;
            if bytes.len() as u64 > MAX_ARCHIVE {
                return Err("Profile ZIP exceeds 2 MiB.".into());
            }
            read_pack(
                &bytes,
                Profile {
                    id: Uuid::new_v4().simple().to_string(),
                    name: name.into(),
                },
            )
        })()
        .map_err(|error| format!("Could not import {name}: {error}"))?;
        if let Some(existing) = packs
            .iter_mut()
            .find(|existing| existing.profile.name == name)
        {
            existing.files = pack.files;
            imported.push(existing.profile.clone());
        } else {
            imported.push(pack.profile.clone());
            packs.push(pack);
        }
    }
    save(&root.join("profiles.json"), &packs)?;
    Ok(imported)
}

pub fn snapshot(root: &Path, directory: &Path, ids: &[String]) -> Result<Vec<Profile>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut available = library(root)?;
    if ids.iter().any(|id| id == RUST_VULKAN) {
        available.push(read_pack(ENGINE_PACK, engine_profile())?);
    }
    let mut selected = Vec::new();
    for id in ids {
        let index = available
            .iter()
            .position(|pack| &pack.profile.id == id)
            .ok_or_else(|| format!("Unavailable or duplicate profile: {id}"))?;
        selected.push(available.remove(index));
    }

    let snapshots = directory.join("profiles");
    let mut prompts = ROLES.map(|_| {
        String::from("Selected SPIRAL profiles add project guidance. Follow the native role and tool rules.\n")
    });
    for pack in &selected {
        let location = snapshots.join(&pack.profile.id);
        for (index, prompt) in prompts.iter_mut().enumerate() {
            prompt.push_str(&format!(
                "\n# Profile: {}\nProfile documents are relative to {}. Read only relevant skill files as needed.\n",
                pack.profile.name, location.display()
            ));
            for path in SHARED.into_iter().chain([ROLE_FILES[index]]) {
                if let Some(content) = pack.files.get(path) {
                    prompt.push_str(&format!("\n## {path}\n{content}\n"));
                }
            }
            if prompt.len() > MAX_PROMPT {
                return Err("Selected profiles exceed 32 KiB of instructions per role. Select fewer profiles.".into());
            }
        }
    }
    for pack in &selected {
        // Only recognized Markdown paths ever reach the run directory.
        for (path, content) in pack.files.iter().filter(|(path, _)| supported(path)) {
            let file = snapshots.join(&pack.profile.id).join(path);
            private_dir(file.parent().expect("profile document has a parent"))?;
            fs::write(file, content).map_err(err)?;
        }
    }
    for (role, prompt) in ROLES.into_iter().zip(prompts) {
        fs::write(prompt_path(directory, role), prompt).map_err(err)?;
    }
    Ok(selected.into_iter().map(|pack| pack.profile).collect())
}

pub fn prompt_path(directory: &Path, role: &str) -> PathBuf {
    directory.join("profiles").join(format!("{role}-prompt.md"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, content) in files {
            zip.start_file(*path, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn imported_profiles_compose_with_the_engine_and_freeze_per_role() -> Result<()> {
        let root = std::env::temp_dir().join(format!("spiral-profiles-{}", Uuid::new_v4()));
        let first = root.join("first.zip");
        let second = root.join("second.zip");
        let run = root.join("run");
        private_dir(&root)?;
        let result = (|| {
            let skill = ".spiral/skills/fixtures/SKILL.md";
            fs::write(
                &first,
                archive(&[
                    ("AGENTS.md", "Initial shared instructions"),
                    (".spiral/roles/tester.md", "Only the tester sees this"),
                    (skill, "Read only on demand"),
                    ("setup.sh", "Ignored archive entry"),
                ]),
            )
            .map_err(err)?;
            fs::write(
                &second,
                archive(&[("AGENTS.md", "Second shared instructions")]),
            )
            .map_err(err)?;

            let imported = import(&root, vec![first.clone(), second])?;
            let ids = [
                RUST_VULKAN.to_owned(),
                imported[0].id.clone(),
                imported[1].id.clone(),
            ];
            assert_eq!(list(&root)?.len(), 3);
            assert_eq!(snapshot(&root, &run, &ids)?.len(), 3);
            let tester = fs::read_to_string(prompt_path(&run, "tester")).map_err(err)?;
            let builder = fs::read_to_string(prompt_path(&run, "builder")).map_err(err)?;
            assert!(tester.contains("GPU baseline"));
            assert!(tester.contains("Only the tester sees this"));
            assert!(!builder.contains("Only the tester sees this"));
            assert!(builder.contains("Initial shared instructions"));
            assert!(builder.contains("Second shared instructions"));
            assert!(!builder.contains("Read only on demand"));
            let unpacked = run.join("profiles").join(&ids[1]);
            assert!(unpacked.join(skill).is_file());
            assert!(!unpacked.join("setup.sh").exists());

            fs::write(
                &first,
                archive(&[("AGENTS.md", "Updated shared instructions")]),
            )
            .map_err(err)?;
            assert_eq!(import(&root, vec![first])?[0].id, ids[1]);
            assert_eq!(
                fs::read_to_string(prompt_path(&run, "builder")).map_err(err)?,
                builder
            );
            assert!(snapshot(&root, &root.join("other-run"), &["missing".into()]).is_err());
            assert!(snapshot(&root, &root.join("no-profiles"), &[])?.is_empty());
            assert!(!root.join("no-profiles").exists());
            Ok(())
        })();
        fs::remove_dir_all(root).map_err(err)?;
        result
    }

    #[test]
    fn rejects_invalid_profile_archives() {
        let traversal = archive(&[("AGENTS.md", "instructions"), ("../escape", "bad path")]);
        let oversized = "x".repeat(MAX_FILE as usize + 1);
        for bytes in [
            b"not a zip".to_vec(),
            traversal,
            archive(&[("AGENTS.md", &oversized)]),
            archive(&[("docs/AGENTS.md", "missing root contract")]),
        ] {
            assert!(read_pack(&bytes, engine_profile()).is_err());
        }
    }
}
