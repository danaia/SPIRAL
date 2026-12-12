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
pub const GENERAL_PROGRAMMING: &str = "general-programming";
const VUE_FLASK: &str = "vue3-pinia-flask-bun";
const BUILT_INS: [(&str, &str, Option<&[u8]>); 3] = [
    (GENERAL_PROGRAMMING, "General Programming", None),
    (
        RUST_VULKAN,
        "Rust Vulkan 3D engine",
        Some(include_bytes!(
            "../../docs/SPIRAL-Qwen-Rust-Engine-Pack.zip"
        )),
    ),
    (
        VUE_FLASK,
        "Vue 3 / Pinia / Flask / Bun",
        Some(include_bytes!(
            "../../docs/SPIRAL-Qwen-Vue3-Pinia-Flask-Bun-Pack.zip"
        )),
    ),
];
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

fn builtin_profile(id: &str, name: &str) -> Profile {
    Profile {
        id: id.into(),
        name: name.into(),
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
    let hidden: Vec<String> = match fs::read(root.join("deleted-builtin-profiles.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(err)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(err(error)),
    };
    Ok(BUILT_INS
        .into_iter()
        .filter(|(id, _, _)| !hidden.iter().any(|item| item == id))
        .map(|(id, name, _)| builtin_profile(id, name))
        .chain(library(root)?.into_iter().map(|pack| pack.profile))
        .collect())
}

pub fn delete(root: &Path, id: &str) -> Result<()> {
    if BUILT_INS.iter().any(|(builtin, _, _)| *builtin == id) {
        let path = root.join("deleted-builtin-profiles.json");
        let mut hidden: Vec<String> = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(err)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(err(error)),
        };
        if !hidden.iter().any(|item| item == id) { hidden.push(id.into()); }
        return save(&path, &hidden);
    }
    let mut packs = library(root)?;
    let original = packs.len();
    packs.retain(|pack| pack.profile.id != id);
    if packs.len() == original { return Err("Skills pack not found.".into()); }
    save(&root.join("profiles.json"), &packs)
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
    for (id, name, archive) in BUILT_INS {
        if ids.iter().any(|selected| selected == id) {
            let profile = builtin_profile(id, name);
            available.push(match archive {
                Some(bytes) => read_pack(bytes, profile)?,
                None => Pack {
                    profile,
                    files: BTreeMap::new(),
                },
            });
        }
    }
    let mut selected = Vec::new();
    for id in ids {
        let index = available
            .iter()
            .position(|pack| &pack.profile.id == id)
            .ok_or_else(|| format!("Unavailable or duplicate profile: {id}"))?;
        selected.push(available.remove(index));
    }

    if selected.iter().all(|pack| pack.files.is_empty()) {
        return Ok(selected.into_iter().map(|pack| pack.profile).collect());
    }
    let snapshots = directory.join("profiles");
    let mut prompts = ROLES.map(|_| {
        String::from("Selected SPIRAL profiles add project guidance. Follow the native role and tool rules.\n")
    });
    for pack in selected.iter().filter(|pack| !pack.files.is_empty()) {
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
    fn built_in_flask_guidance_and_general_programming() -> Result<()> {
        let root = std::env::temp_dir().join(format!("spiral-profiles-{}", Uuid::new_v4()));
        private_dir(&root)?;
        let result = (|| {
            let catalog = list(&root)?;
            assert!(catalog.iter().any(|profile| profile.id == VUE_FLASK));
            let general_run = root.join("general-run");
            let general = snapshot(&root, &general_run, &[GENERAL_PROGRAMMING.into()])?;
            assert_eq!(general[0].name, "General Programming");
            assert!(!general_run.exists());

            let flask_run = root.join("flask-run");
            let selected = snapshot(
                &root,
                &flask_run,
                &[GENERAL_PROGRAMMING.into(), VUE_FLASK.into()],
            )?;
            assert_eq!(selected.len(), 2);
            let prompt = fs::read_to_string(prompt_path(&flask_run, "builder")).map_err(err)?;
            assert!(prompt.contains("Vue 3 + Pinia + Flask API execution contract"));
            assert!(prompt.contains("## .spiral/roles/builder.md"));
            assert!(!prompt.contains("## .spiral/roles/tester.md"));
            assert!(!prompt.contains("General Programming"));
            assert!(flask_run
                .join("profiles")
                .join(VUE_FLASK)
                .join(".spiral/skills/flask-blueprints/SKILL.md")
                .is_file());
            Ok(())
        })();
        fs::remove_dir_all(root).map_err(err)?;
        result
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
            assert_eq!(list(&root)?.len(), BUILT_INS.len() + imported.len());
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
            assert!(read_pack(&bytes, builtin_profile("test", "Test")).is_err());
        }
    }
}
