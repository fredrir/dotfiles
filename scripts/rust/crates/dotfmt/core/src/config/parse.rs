use dotfile_lang::{Kind, Node};
use ignore::gitignore::GitignoreBuilder;

use super::*;

struct List {
    key: &'static str,
    separator: &'static str,
    presets: bool,
}

const LISTS: [List; 7] = [
    List::of("import_internal", ","),
    List {
        key: "import_groups",
        separator: "|",
        presets: true,
    },
    List::of("lists", ","),
    List::of("no_indent_envs", ","),
    List::of("tailwind_attributes", ","),
    List::of("tailwind_functions", ","),
    List::of("verbatims", ","),
];

impl List {
    const fn of(key: &'static str, separator: &'static str) -> Self {
        Self {
            key,
            separator,
            presets: false,
        }
    }

    fn find(key: &str) -> Option<&'static Self> {
        LISTS.iter().find(|list| list.key == key)
    }
}

pub fn is_list(key: &str) -> bool {
    matches!(key, "included_languages" | "excluded_languages") || List::find(key).is_some()
}

pub fn list_value<'a>(key: &str, items: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let list = List::find(key)?;
    Some(items.into_iter().collect::<Vec<_>>().join(list.separator))
}

pub fn takes_scalar(key: &str, value: &str) -> bool {
    !is_list(key)
        || List::find(key).is_some_and(|list| list.presets && !value.contains(list.separator))
}

pub fn list_hint(key: &str) -> String {
    format!("{key} is a list: write {key} {{ }} with one item per line")
}

pub(super) fn parse(source: &str, path: &Path, root: &Path) -> Result<Layer, Diagnostic> {
    let nodes = dotfile_lang::parse(source)
        .strict()
        .map_err(|error| Diagnostic::config(path, error.line, error.kind.to_string()))?;
    let reader = Reader { path, root };
    let mut layer = Layer::default();
    let mut global_seen = false;
    for node in &nodes {
        let name = normalized(node);
        match name.as_str() {
            "" => {
                if global_seen {
                    return Err(reader.error(node, "duplicate global block"));
                }
                global_seen = true;
                let local = reader.settings(node, true)?;
                layer.global = local.settings;
                if local.includes.is_some() {
                    if layer.includes.is_some() {
                        return Err(reader.error(node, "duplicate included_files block"));
                    }
                    layer.includes = local.includes;
                }
                if local.excludes.is_some() {
                    if layer.excludes.is_some() {
                        return Err(reader.error(node, "duplicate excluded_files block"));
                    }
                    layer.excludes = local.excludes;
                }
                layer.included_languages = local.included_languages;
                layer.excluded_languages = local.excluded_languages;
            }
            "included_files" | "include" => {
                reader.patterns(node, "included_files", &mut layer.includes)?;
            }
            "excluded_files" | "exclude" => {
                reader.patterns(node, "excluded_files", &mut layer.excludes)?;
            }
            _ => {
                let language =
                    Language::parse(&name).map_err(|message| reader.error(node, message))?;
                if layer.languages.contains_key(&language) {
                    return Err(reader.error(node, format!("duplicate {} block", language.name())));
                }
                layer
                    .languages
                    .insert(language, reader.settings(node, false)?);
            }
        }
    }
    Ok(layer)
}

fn normalized(node: &Node) -> String {
    node.name.text.replace('-', "_")
}

fn children(node: &Node) -> &[Node] {
    node.block().map_or(&[], |block| &block.nodes)
}

struct Reader<'a> {
    path: &'a Path,
    root: &'a Path,
}

impl Reader<'_> {
    fn error(&self, node: &Node, message: impl Display) -> Diagnostic {
        Diagnostic::config(self.path, node.line, message.to_string())
    }

    fn settings(&self, block: &Node, global: bool) -> Result<Local, Diagnostic> {
        let mut local = Local {
            enabled: Some(true),
            ..Local::default()
        };
        let mut enabled_seen = false;
        for node in children(block) {
            let name = normalized(node);
            let value = match &node.kind {
                Kind::Block(_) => {
                    if let Some(value) = self.block(node, &name, global, &mut local)? {
                        self.insert(&mut local, node, name, value, global)?;
                    }
                    continue;
                }
                Kind::Setting { value, .. } if !name.chars().any(char::is_whitespace) => value,
                _ => {
                    return Err(self.error(node, "expected a setting in the form key = value"));
                }
            };
            if value.text.is_empty() && !value.quoted {
                return Err(self.error(node, "missing setting value"));
            }
            let value = value.text.as_str();
            if name == "enabled" && !global {
                if enabled_seen {
                    return Err(self.error(node, "duplicate setting 'enabled'"));
                }
                enabled_seen = true;
                local.enabled = Some(match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(self.error(node, "enabled must be true or false")),
                });
                continue;
            }
            if global {
                match name.as_str() {
                    "width" | "indent" => {
                        if value
                            .parse::<usize>()
                            .ok()
                            .filter(|number| *number > 0)
                            .is_none()
                        {
                            return Err(
                                self.error(node, format!("{name} must be a positive integer"))
                            );
                        }
                    }
                    "final_newline" | "repair" => {
                        if value != "true" && value != "false" {
                            return Err(self.error(node, format!("{name} must be true or false")));
                        }
                    }
                    "quote_style" => {
                        if !matches!(
                            value,
                            "double"
                                | "single"
                                | "auto"
                                | "auto-prefer-double"
                                | "auto-prefer-single"
                        ) {
                            return Err(self.error(node, "quote_style must be double, single, auto, auto-prefer-double, or auto-prefer-single"));
                        }
                    }
                    "included_languages" | "excluded_languages" => {
                        return Err(self.error(node, list_hint(&name)));
                    }
                    _ => return Err(self.error(node, format!("unknown global setting '{name}'"))),
                }
            }
            if !takes_scalar(&name, value) {
                return Err(self.error(node, list_hint(&name)));
            }
            self.insert(&mut local, node, name, value.to_owned(), global)?;
        }
        Ok(local)
    }

    fn insert(
        &self,
        local: &mut Local,
        node: &Node,
        name: String,
        value: String,
        global: bool,
    ) -> Result<(), Diagnostic> {
        let setting = Setting {
            value,
            source: self.path.to_path_buf(),
            line: node.line,
            global,
        };
        if local.settings.insert(name.clone(), setting).is_some() {
            return Err(self.error(node, format!("duplicate setting '{name}'")));
        }
        Ok(())
    }

    fn block(
        &self,
        node: &Node,
        name: &str,
        global: bool,
        local: &mut Local,
    ) -> Result<Option<String>, Diagnostic> {
        let languages = match name {
            "included_files" | "include" => {
                self.patterns(node, "included_files", &mut local.includes)?;
                return Ok(None);
            }
            "excluded_files" | "exclude" => {
                self.patterns(node, "excluded_files", &mut local.excludes)?;
                return Ok(None);
            }
            "included_languages" if global => &mut local.included_languages,
            "excluded_languages" if global => &mut local.excluded_languages,
            _ => {
                if global || List::find(name).is_none() {
                    return Err(self.error(node, format!("unknown nested block '{name}'")));
                }
                return Ok(list_value(name, self.items(node, name)?));
            }
        };
        let mut listed = BTreeSet::new();
        for (item, entry) in self.items(node, name)?.into_iter().zip(children(node)) {
            listed.insert(Language::parse(item).map_err(|message| self.error(entry, message))?);
        }
        if languages.replace(listed).is_some() {
            return Err(self.error(node, format!("duplicate setting '{name}'")));
        }
        Ok(None)
    }

    fn items<'a>(&self, node: &'a Node, name: &str) -> Result<Vec<&'a str>, Diagnostic> {
        children(node)
            .iter()
            .map(|entry| {
                let text = entry.name.text.as_str();
                let separated =
                    !text.starts_with('/') && (text.ends_with(',') || text.contains(", "));
                if entry.kind != Kind::Item || (separated && !entry.name.quoted) {
                    return Err(self.error(entry, format!("{name} takes one item per line")));
                }
                Ok(text)
            })
            .collect()
    }

    fn patterns(
        &self,
        node: &Node,
        name: &str,
        target: &mut Option<Arc<PatternLayer>>,
    ) -> Result<(), Diagnostic> {
        if target.is_some() {
            return Err(self.error(node, format!("duplicate {name} block")));
        }
        let mut builder = GitignoreBuilder::new(self.root);
        for entry in children(node) {
            super::patterns::add_pattern(&mut builder, self.path, &entry.name.text)
                .map_err(|error| self.error(entry, error))?;
        }
        let matcher = builder.build().map_err(|error| self.error(node, error))?;
        *target = Some(Arc::new(PatternLayer {
            root: self.root.to_path_buf(),
            matcher,
        }));
        Ok(())
    }
}
