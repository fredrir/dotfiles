use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};
use url::Url;

use crate::settings::{Settings, read_jsonc};

#[derive(Clone, Debug)]
pub struct Environment {
    pub home: PathBuf,
    pub user: PathBuf,
    pub machine: Option<PathBuf>,
    pub extensions: Vec<PathBuf>,
    pub runtime: PathBuf,
    pub path: Option<OsString>,
}

impl Environment {
    pub fn from_process() -> Option<Self> {
        let home = std::env::home_dir()?;
        let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let user = if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Code/User")
        } else {
            var("XDG_CONFIG_HOME")
                .map_or_else(|| home.join(".config"), PathBuf::from)
                .join("Code/User")
        };
        let server = home.join(".vscode-server");
        Some(Self {
            machine: Some(server.join("data/Machine/settings.json")),
            extensions: vec![home.join(".vscode/extensions"), server.join("extensions")],
            runtime: var("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from),
            path: var("PATH"),
            user,
            home,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Extension {
    pub path: PathBuf,
}

impl Extension {
    pub fn file(&self, relative: &str) -> Option<PathBuf> {
        Some(self.path.join(relative)).filter(|path| path.is_file())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Extensions(BTreeMap<String, Extension>);

impl Extensions {
    pub fn load(roots: &[PathBuf]) -> Self {
        let mut found = BTreeMap::new();
        for root in roots {
            for (id, path) in listed(root) {
                found.entry(id).or_insert(Extension { path });
            }
        }
        Self(found)
    }

    pub fn get(&self, id: &str) -> Option<&Extension> {
        self.0.get(&id.to_ascii_lowercase())
    }

    pub fn defaults(&self, ids: &[&str]) -> Map<String, Value> {
        ids.iter()
            .filter_map(|id| self.get(id))
            .filter_map(|extension| read_jsonc(&extension.path.join("package.json")))
            .flat_map(|manifest| configuration_defaults(&manifest))
            .collect()
    }
}

#[derive(Deserialize)]
struct Listed {
    identifier: Identifier,
    version: String,
    #[serde(rename = "relativeLocation")]
    relative: Option<String>,
}

#[derive(Deserialize)]
struct Identifier {
    id: String,
}

fn listed(root: &Path) -> Vec<(String, PathBuf)> {
    let Some(entries) = fs::read_to_string(root.join("extensions.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Listed>>(&text).ok())
    else {
        return Vec::new();
    };
    let mut newest: BTreeMap<String, (Vec<u64>, PathBuf)> = BTreeMap::new();
    for entry in entries {
        let Some(relative) = entry.relative else {
            continue;
        };
        let path = root.join(relative);
        if !path.is_dir() {
            continue;
        }
        let version = numeric(&entry.version);
        let id = entry.identifier.id.to_ascii_lowercase();
        if newest
            .get(&id)
            .is_none_or(|(current, _)| version > *current)
        {
            newest.insert(id, (version, path));
        }
    }
    newest
        .into_iter()
        .map(|(id, (_, path))| (id, path))
        .collect()
}

fn numeric(version: &str) -> Vec<u64> {
    version
        .split(['.', '-'])
        .map_while(|part| part.parse().ok())
        .collect()
}

fn configuration_defaults(manifest: &Value) -> Vec<(String, Value)> {
    let configuration = &manifest["contributes"]["configuration"];
    let blocks = match configuration {
        Value::Array(blocks) => blocks.iter().collect(),
        block => vec![block],
    };
    blocks
        .into_iter()
        .filter_map(|block| block["properties"].as_object())
        .flatten()
        .filter_map(|(key, schema)| Some((key.clone(), schema.get("default")?.clone())))
        .collect()
}

#[derive(Clone, Debug)]
pub struct Workspace {
    pub root: PathBuf,
    pub settings: Settings,
}

impl Workspace {
    pub fn guess(path: &Path, environment: &Environment, defaults: &Map<String, Value>) -> Self {
        let state =
            read_jsonc(&environment.user.join("globalStorage/storage.json")).unwrap_or(Value::Null);
        let associations = associations(&state);
        let root = ancestor_with(path, ".vscode/settings.json")
            .filter(|root| *root != environment.home)
            .or_else(|| ancestor_with(path, ".git"))
            .or_else(|| {
                associations
                    .iter()
                    .filter_map(|opened| ancestor_matching(path, &opened.folder))
                    .max_by_key(|ancestor| ancestor.components().count())
            })
            .or_else(|| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("/"));
        let canonical_root = canonical(&root);
        let opened = associations
            .into_iter()
            .filter(|opened| opened.folder == canonical_root)
            .min_by_key(|opened| opened.workspace.is_some());

        let mut settings = Settings::default();
        settings.layer(defaults);
        let profile = opened.as_ref().and_then(|opened| opened.profile.as_deref());
        settings.layer_file(&user_settings(environment, &state, profile));
        if let Some(machine) = &environment.machine {
            settings.layer_file(machine);
        }
        if let Some(workspace) = opened.as_ref().and_then(|opened| opened.workspace.as_ref())
            && let Some(flat) = read_jsonc(workspace)
                .as_ref()
                .and_then(|file| file["settings"].as_object())
        {
            settings.layer(flat);
        }
        settings.layer_file(&root.join(".vscode/settings.json"));
        Self { root, settings }
    }
}

struct Opened {
    folder: PathBuf,
    workspace: Option<PathBuf>,
    profile: Option<String>,
}

fn associations(state: &Value) -> Vec<Opened> {
    let Some(workspaces) = state["profileAssociations"]["workspaces"].as_object() else {
        return Vec::new();
    };
    workspaces
        .iter()
        .filter_map(|(uri, profile)| Some((local_path(uri)?, profile.as_str()?.to_owned())))
        .flat_map(|(location, profile)| {
            if location
                .extension()
                .is_some_and(|extension| extension == "code-workspace")
            {
                workspace_folders(&location)
                    .into_iter()
                    .map(|folder| Opened {
                        folder,
                        workspace: Some(location.clone()),
                        profile: Some(profile.clone()),
                    })
                    .collect()
            } else {
                vec![Opened {
                    folder: canonical(&location),
                    workspace: None,
                    profile: Some(profile),
                }]
            }
        })
        .collect()
}

fn workspace_folders(file: &Path) -> Vec<PathBuf> {
    let base = file.parent().unwrap_or(Path::new("/"));
    read_jsonc(file)
        .and_then(|workspace| workspace["folders"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|folder| {
            folder["path"]
                .as_str()
                .map(|path| base.join(path))
                .or_else(|| folder["uri"].as_str().and_then(local_path))
        })
        .map(|folder| canonical(&folder))
        .collect()
}

fn user_settings(environment: &Environment, state: &Value, profile: Option<&str>) -> PathBuf {
    let default = environment.user.join("settings.json");
    let Some(profile) = profile else {
        return default;
    };
    let own_settings = state["userDataProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|candidate| candidate["location"].as_str() == Some(profile))
        .is_some_and(|candidate| candidate["useDefaultFlags"]["settings"] != Value::Bool(true));
    if own_settings {
        let path = environment
            .user
            .join("profiles")
            .join(profile)
            .join("settings.json");
        if path.is_file() {
            return path;
        }
    }
    default
}

pub fn local_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri)
        .ok()
        .filter(|url| url.scheme() == "file")?
        .to_file_path()
        .ok()
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn ancestor_matching(path: &Path, folder: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| canonical(ancestor) == folder)
        .map(Path::to_path_buf)
}

pub fn ancestor_with(path: &Path, marker: &str) -> Option<PathBuf> {
    path.ancestors()
        .skip(1)
        .find(|directory| directory.join(marker).exists())
        .map(Path::to_path_buf)
}

#[cfg(test)]
#[path = "../tests/unit/vscode_tests.rs"]
mod tests;
