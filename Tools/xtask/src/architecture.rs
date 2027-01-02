//! Declared dependencies and imports of the Swift targets, without running the
//! input method.
//!
//! Packages/IMECore/Package.swift holds what every system shares. Nothing that
//! only macOS has may be imported there.
use crate::failure::{Failure, Result};
use crate::options::Options;
use crate::text::quoted;
use crate::{files, json};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Layer {
    name: &'static str,
    dependencies: &'static [&'static str],
    /// Modules of the system that it may import.
    system: &'static [&'static str],
    place: Place,
}

#[derive(PartialEq)]
enum Place {
    App,
    /// The same directory in both packages.
    Shared,
    OnlyShared,
}

const LAYERS: [Layer; 10] = [
    Layer {
        name: "Updating",
        dependencies: &["Application", "Sparkle"],
        system: &["Foundation"],
        place: Place::App,
    },
    Layer {
        name: "Domain",
        dependencies: &[],
        system: &["Foundation"],
        place: Place::Shared,
    },
    Layer {
        name: "Application",
        dependencies: &["Domain"],
        system: &["Foundation"],
        place: Place::Shared,
    },
    Layer {
        name: "Session",
        dependencies: &["Application", "Domain"],
        system: &["Foundation"],
        place: Place::Shared,
    },
    Layer {
        name: "SettingsFeature",
        dependencies: &["Application", "Domain"],
        system: &["Foundation", "Combine", "CryptoKit", "CommonCrypto"],
        place: Place::Shared,
    },
    Layer {
        name: "SettingsUI",
        dependencies: &["Domain", "SettingsFeature"],
        system: &["Foundation", "SwiftUI", "AppKit", "UniformTypeIdentifiers"],
        place: Place::App,
    },
    Layer {
        name: "Infrastructure",
        dependencies: &["Application", "CSQLite", "Domain"],
        system: &["Foundation"],
        place: Place::Shared,
    },
    Layer {
        name: "ProcessEngine",
        dependencies: &["Application", "Domain", "Infrastructure"],
        system: &["Foundation", "Darwin"],
        place: Place::App,
    },
    Layer {
        name: "EmbeddedEngine",
        dependencies: &["Application", "COreoreIMECore", "Domain", "Infrastructure"],
        system: &["Foundation"],
        place: Place::OnlyShared,
    },
    Layer {
        name: "PortableHost",
        dependencies: &[
            "Application",
            "Domain",
            "EmbeddedEngine",
            "Infrastructure",
            "Session",
            "SettingsFeature",
        ],
        system: &["Foundation"],
        place: Place::OnlyShared,
    },
];
/// Without an entry above: C code.
const SHARED_CODE_IN_C: [&str; 2] = ["CSQLite", "COreoreIMECore"];

const IMPORT: &str = r"(?m)^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|internal|private)\s+)?import\s+(?:(?:typealias|struct|class|enum|protocol|let|var|func)\s+)?([A-Za-z_]\w*)";

/// What reaches other applications, the clipboard, the network or a log stays in
/// one place each, where its limits are. See docs/access.md.
const GUARDED: [(&str, &[&str]); 8] = [
    (r"\bAXUIElement", &["AccessibleCaret.swift"]),
    // Whether a field is protected is asked in one place; see InputProtection.
    (r"\bIsSecureEventInputEnabled\b", &["SecureInput.swift"]),
    (
        r"\.attributedSubstring\(|firstRect\(forCharacterRange",
        &["Controller.swift"],
    ),
    (r"\bNSPasteboard\b", &["SystemClipboard.swift"]),
    (
        r"\b(?:Logger\(|os_log|NSLog|OSLog\b)",
        &["IMKDiagnostics.swift"],
    ),
    (
        r"(?:^|[^\w.])(?P<use>(?:print|debugPrint|dump)\()",
        &["main.swift"],
    ),
    (
        r"\b(?:CGEvent\w*|CGWindowList\w*|IOHID\w*|SCStream|SCShareableContent|NSAppleScript|NSAppleEventDescriptor)\b|add(?:Global|Local)MonitorForEvents",
        &[],
    ),
    (
        r"\b(?:URLSession|URLRequest|NWConnection|NWListener|CFSocket\w*|CFStreamCreatePair\w*)\b",
        &[],
    ),
];

struct Target {
    path: PathBuf,
    dependencies: BTreeSet<String>,
}

type Targets = BTreeMap<String, Target>;

pub fn run(root: &Path, arguments: &[String]) -> Result<()> {
    Options::parse(arguments, &[], &[], 0)?;
    let app = declared(root)?;
    let core = declared(&root.join("Packages/IMECore"))?;
    let (layers, issues) = check(root, &app, &core)?;
    let report = json!({"passed": issues.is_empty(), "layers": layers, "issues": issues});
    let output = root.join("build/qa/architecture-check.json");
    files::create_directory(&root.join("build/qa"))?;
    files::write(&output, json::ascii(json::indented(&report, 2)))?;
    for issue in &issues {
        println!("FAIL {issue}");
    }
    if !issues.is_empty() {
        return Err(Failure::reported());
    }
    println!(
        "Architecture dependencies and imports: {} layers passed",
        LAYERS.len()
    );
    Ok(())
}

fn declared(directory: &Path) -> Result<Targets> {
    let manifest = files::output(
        Command::new("swift")
            .args(["package", "dump-package"])
            .current_dir(directory),
    )?;
    targets(directory, &serde_json::from_str(&manifest)?)
}

fn targets(directory: &Path, manifest: &Value) -> Result<Targets> {
    let mut found = Targets::new();
    for target in json::list(manifest, "targets")? {
        let name = json::text(target, "name")?;
        let path = match target["path"].as_str() {
            Some(path) if !path.is_empty() => directory.join(path),
            _ => directory.join("Sources").join(name),
        };
        let mut dependencies = BTreeSet::new();
        for item in json::list(target, "dependencies")? {
            let named = ["byName", "target", "product"]
                .into_iter()
                .find_map(|kind| item[kind][0].as_str())
                .ok_or_else(|| Failure::from(format!("{name}: unknown dependency {item}")))?;
            dependencies.insert(named.to_string());
        }
        found.insert(name.into(), Target { path, dependencies });
    }
    Ok(found)
}

/// Swift ends a line at a lone carriage return, too.
fn source(path: &Path) -> Result<String> {
    Ok(files::read(path)?.replace('\r', "\n"))
}

fn swift_files(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut found = files::below(directory)?;
    found.retain(|path| path.extension().is_some_and(|e| e == "swift"));
    Ok(found)
}

fn check(root: &Path, app: &Targets, core: &Targets) -> Result<(Vec<Value>, Vec<String>)> {
    let (mut layers, mut issues) = (Vec::new(), Vec::new());
    let shared: BTreeSet<&str> = LAYERS
        .iter()
        .filter(|layer| layer.place != Place::App)
        .map(|layer| layer.name)
        .chain(SHARED_CODE_IN_C)
        .collect();
    if !core.keys().map(String::as_str).eq(shared) {
        let names = quoted(core.keys());
        issues.push(format!("Packages/IMECore: unexpected targets {names}"));
    }
    let import = Regex::new(IMPORT).expect("a valid pattern");
    for layer in &LAYERS {
        let name = layer.name;
        let places: &[&Targets] = match layer.place {
            Place::App => &[app],
            Place::Shared => &[app, core],
            Place::OnlyShared => &[core],
        };
        let found: Vec<&Target> = places.iter().filter_map(|t| t.get(name)).collect();
        if found.len() != places.len() || found.iter().any(|t| t.path != found[0].path) {
            issues.push(format!(
                "Missing target {name}, or one that is not the same in both packages"
            ));
            continue;
        }
        for target in &found {
            if !target.dependencies.iter().eq(layer.dependencies) {
                issues.push(format!(
                    "{name}: expected dependencies {}, got {}",
                    quoted(layer.dependencies),
                    quoted(&target.dependencies)
                ));
            }
        }
        let mut imports = BTreeSet::new();
        for path in swift_files(&found[0].path)? {
            for module in import.captures_iter(&source(&path)?) {
                let module = &module[1];
                imports.insert(module.to_string());
                if !layer.dependencies.contains(&module) && !layer.system.contains(&module) {
                    let file = files::name_in(root, &path)?;
                    issues.push(format!("{file}: forbidden import {module}"));
                }
            }
        }
        layers
            .push(json!({"target": name, "dependencies": layer.dependencies, "imports": imports}));
    }
    issues.extend(misplaced(root, app, core)?);
    Ok((layers, issues))
}

fn misplaced(root: &Path, app: &Targets, core: &Targets) -> Result<Vec<String>> {
    let mut sources = BTreeSet::new();
    for target in app.values().chain(core.values()) {
        for path in swift_files(&target.path)? {
            if !files::name_in(root, &path)?
                .split('/')
                .any(|part| part == "Tests")
            {
                sources.insert(path);
            }
        }
    }
    sources.extend(swift_files(&root.join("Apps"))?);
    let guarded = GUARDED.map(|(api, places)| (Regex::new(api).expect("a valid pattern"), places));
    let mut issues = Vec::new();
    for path in sources {
        let text = source(&path)?;
        for (api, places) in &guarded {
            if places.iter().any(|place| path.ends_with(place)) {
                continue;
            }
            if let Some(found) = api.captures(&text) {
                let name = files::name_in(root, &path)?;
                let what = found
                    .name("use")
                    .unwrap_or_else(|| found.get(0).expect("the match"));
                issues.push(format!("{name}: {} may not be used here", what.as_str()));
            }
        }
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    /// Both packages as they have to be, with one file in each target.
    fn packages(folder: &Folder) -> (Targets, Targets) {
        let (mut app, mut core) = (Targets::new(), Targets::new());
        let target = |name: &str, dependencies: &[&str]| Target {
            path: folder.path("Sources").join(name),
            dependencies: dependencies.iter().map(|d| d.to_string()).collect(),
        };
        for layer in &LAYERS {
            folder.write(
                &format!("Sources/{}/a.swift", layer.name),
                "import Foundation\n",
            );
            if layer.place != Place::OnlyShared {
                app.insert(layer.name.into(), target(layer.name, layer.dependencies));
            }
            if layer.place != Place::App {
                core.insert(layer.name.into(), target(layer.name, layer.dependencies));
            }
        }
        for name in SHARED_CODE_IN_C {
            core.insert(name.into(), target(name, &[]));
        }
        folder.write("Apps/main.swift", "print(\"a\")\n");
        (app, core)
    }

    fn issues(folder: &Folder, app: &Targets, core: &Targets) -> Vec<String> {
        check(folder.root(), app, core).unwrap().1
    }

    #[test]
    fn layers_as_declared_pass() {
        let folder = Folder::new();
        let (app, core) = packages(&folder);
        let (layers, issues) = check(folder.root(), &app, &core).unwrap();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(layers.len(), LAYERS.len());
        assert_eq!(
            layers[0],
            json!({"target": "Updating", "dependencies": ["Application", "Sparkle"], "imports": ["Foundation"]})
        );
        assert!(LAYERS.iter().all(|layer| layer.dependencies.is_sorted()));
    }

    #[test]
    fn other_dependencies_and_targets_are_found() {
        let folder = Folder::new();
        let (mut app, mut core) = packages(&folder);
        app.get_mut("Domain")
            .unwrap()
            .dependencies
            .insert("AppKit".into());
        assert_eq!(
            issues(&folder, &app, &core),
            ["Domain: expected dependencies [], got ['AppKit']"]
        );
        app.get_mut("Domain").unwrap().dependencies.clear();
        core.get_mut("Session")
            .unwrap()
            .dependencies
            .remove("Domain");
        assert_eq!(issues(&folder, &app, &core).len(), 1);
        core.get_mut("Session")
            .unwrap()
            .dependencies
            .insert("Domain".into());
        core.get_mut("Session").unwrap().path = folder.path("Sources/Other");
        assert_eq!(issues(&folder, &app, &core).len(), 1);
        core.remove("Session");
        assert_eq!(issues(&folder, &app, &core).len(), 2);
        let (mut app, mut core) = packages(&folder);
        app.remove("Updating");
        assert_eq!(issues(&folder, &app, &core).len(), 1);
        core.insert(
            "New".into(),
            Target {
                path: folder.path("Sources/New"),
                dependencies: BTreeSet::new(),
            },
        );
        assert_eq!(issues(&folder, &app, &core).len(), 2);
    }

    #[test]
    fn forbidden_imports_are_found() {
        let folder = Folder::new();
        let (app, core) = packages(&folder);
        for line in [
            "import AppKit",
            "  @testable import AppKit",
            "@_spi(Some) public import AppKit",
            "import class AppKit.NSView",
            "// a\rimport AppKit",
            "import Foundation\r\nimport AppKit",
        ] {
            folder.write("Sources/Domain/Deep/b.swift", line);
            assert_eq!(
                issues(&folder, &app, &core),
                ["Sources/Domain/Deep/b.swift: forbidden import AppKit"],
                "{line}"
            );
        }
        folder.write(
            "Sources/Domain/Deep/b.swift",
            "// import AppKit\nlet important = 1\n",
        );
        assert!(issues(&folder, &app, &core).is_empty());
    }

    #[test]
    fn what_reaches_out_stays_in_its_place() {
        let folder = Folder::new();
        let (app, core) = packages(&folder);
        for (code, place) in [
            (
                "AXUIElementCreateSystemWide()",
                Some("AccessibleCaret.swift"),
            ),
            ("IsSecureEventInputEnabled()", Some("SecureInput.swift")),
            (
                "client.attributedSubstring(from: a)",
                Some("Controller.swift"),
            ),
            (
                "a.firstRect(forCharacterRange: b)",
                Some("Controller.swift"),
            ),
            ("NSPasteboard.general", Some("SystemClipboard.swift")),
            ("Logger(subsystem: a)", Some("IMKDiagnostics.swift")),
            ("NSLog(a)", Some("IMKDiagnostics.swift")),
            ("print(a)", Some("main.swift")),
            ("a;dump(a)", Some("main.swift")),
            ("CGEventTapCreate()", None),
            ("NSEvent.addGlobalMonitorForEvents", None),
            ("URLSession.shared", None),
            ("NWConnection(a)", None),
        ] {
            for (directory, reported) in [
                ("Apps/New", 1),
                ("Sources/Session", 1),
                ("Sources/Session/Tests", 0),
            ] {
                let file = format!("{directory}/other.swift");
                folder.write(&file, code);
                let found = issues(&folder, &app, &core);
                assert_eq!(found.len(), reported, "{file}: {code}");
                assert!(found.iter().all(|issue| issue.starts_with(&file)));
                std::fs::remove_file(folder.path(&file)).unwrap();
            }
            if let Some(place) = place {
                folder.write(&format!("Apps/New/{place}"), code);
                assert!(issues(&folder, &app, &core).is_empty(), "{place}");
                std::fs::remove_file(folder.path(&format!("Apps/New/{place}"))).unwrap();
            }
        }
        // Names of its own that only look alike.
        folder.write(
            "Apps/a.swift",
            "document.print(a)\nblueprint(a)\nMyURLSessionLike()\n",
        );
        assert!(issues(&folder, &app, &core).is_empty());
    }

    #[test]
    fn manifests_are_read_whole() {
        let manifest = json!({"targets": [
            {"name": "A", "path": "Else/A", "dependencies": [{"byName": ["B", null]}, {"product": ["C", "D", null, null]}]},
            {"name": "B", "dependencies": [{"target": ["E", null]}]},
        ]});
        let found = targets(Path::new("/r"), &manifest).unwrap();
        assert_eq!(found["A"].path, Path::new("/r/Else/A"));
        assert_eq!(quoted(&found["A"].dependencies), "['B', 'C']");
        assert_eq!(found["B"].path, Path::new("/r/Sources/B"));
        let unknown = json!({"targets": [{"name": "A", "dependencies": [{"new": ["B"]}]}]});
        assert!(targets(Path::new("/r"), &unknown).is_err());
    }
}
