//! Guard: the native Tailwind project/engine path must not spawn Node or any
//! other process. The legacy Node bridge has been deleted.

use std::fs;
use std::path::Path;

fn rust_sources(root: &Path, files: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, files);
        } else if path.extension().and_then(|value| value.to_str()) == Some("rs") {
            files.push(path);
        }
    }
}

#[test]
fn native_tailwind_has_no_process_or_node_execution() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = manifest.join("src");
    let mut files = Vec::new();
    rust_sources(&src, &mut files);
    assert!(!files.is_empty());

    for path in files {
        let text = fs::read_to_string(&path).expect("source");
        for forbidden in [
            "std::process::Command",
            "Command::new",
            "process::Command",
            "node_binary",
            "node_modules/.bin",
        ] {
            assert!(
                !text.contains(forbidden),
                "{} must not contain {forbidden:?}",
                path.display()
            );
        }
    }

    let project = manifest.join("src/project");
    let mut project_files = Vec::new();
    rust_sources(&project, &mut project_files);
    for path in project_files {
        let text = fs::read_to_string(&path).expect("project source");
        assert!(
            !text.contains("tailwindcss/lib") && !text.contains("tailwindcss/scripts"),
            "{} must not invoke the Tailwind JavaScript implementation",
            path.display()
        );
    }
}
