//! Folders for the app launcher: groups of apps stored in config.json under "AppFolders".
//! A folder always holds at least two apps; taking one out of a two-app folder dissolves it and
//! leaves the other app in the app grid, as Android does.

use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub apps: Vec<String>,
}

pub fn load() -> Vec<Folder> {
    let Some(v) = crate::config::read_disk() else { return Vec::new() };
    let Some(arr) = v.get("AppFolders").and_then(Value::as_array) else { return Vec::new() };
    arr.iter()
        .filter_map(|o| {
            let name = o.get("Name").and_then(Value::as_str)?.to_string();
            let mut apps: Vec<String> = o
                .get("Apps")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect();
            apps.dedup();
            (apps.len() >= 2).then_some(Folder { name, apps })
        })
        .collect()
}

pub fn save(folders: &[Folder]) {
    let arr: Vec<Value> = folders.iter().map(|f| json!({ "Name": f.name, "Apps": f.apps })).collect();
    crate::config::save_key("AppFolders", Value::Array(arr));
}

pub fn folder_of(folders: &[Folder], spec: &str) -> Option<usize> {
    folders.iter().position(|f| f.apps.iter().any(|s| s == spec))
}

fn unique_name(folders: &[Folder]) -> String {
    if !folders.iter().any(|f| f.name == "Folder") {
        return "Folder".into();
    }
    for n in 2.. {
        let name = format!("Folder {n}");
        if !folders.iter().any(|f| f.name == name) {
            return name;
        }
    }
    unreachable!()
}

/// Take `spec` out of whatever folder holds it. A folder left with fewer than two apps is dissolved
/// (its other app returns to the app grid). Returns whether anything changed.
fn detach(folders: &mut Vec<Folder>, spec: &str) -> bool {
    let Some(fi) = folder_of(folders, spec) else { return false };
    folders[fi].apps.retain(|s| s != spec);
    if folders[fi].apps.len() < 2 {
        folders.remove(fi);
    }
    true
}

/// Make a new folder holding `a` and `b` (taking them out of any folders they were in first).
pub fn create(folders: &mut Vec<Folder>, a: &str, b: &str) -> bool {
    if a == b {
        return false;
    }
    detach(folders, a);
    detach(folders, b);
    let name = unique_name(folders);
    folders.push(Folder { name, apps: vec![a.to_string(), b.to_string()] });
    true
}

/// Put `spec` into folder `fi` (moving it out of another folder if needed).
pub fn add(folders: &mut Vec<Folder>, fi: usize, spec: &str) -> bool {
    let Some(name) = folders.get(fi).map(|f| f.name.clone()) else { return false };
    if folders[fi].apps.iter().any(|s| s == spec) {
        return false;
    }
    detach(folders, spec);
    let Some(target) = folders.iter_mut().find(|f| f.name == name) else { return false };
    target.apps.push(spec.to_string());
    true
}

/// Take `spec` out of folder `fi`. A folder left with fewer than two apps is dissolved.
pub fn remove(folders: &mut Vec<Folder>, fi: usize, spec: &str) -> bool {
    let Some(f) = folders.get_mut(fi) else { return false };
    let before = f.apps.len();
    f.apps.retain(|s| s != spec);
    if f.apps.len() == before {
        return false;
    }
    if f.apps.len() < 2 {
        folders.remove(fi);
    }
    true
}

/// Drop apps that are no longer installed; dissolve folders left with fewer than two apps.
pub fn prune(folders: &mut Vec<Folder>, exists: impl Fn(&str) -> bool) -> bool {
    let before = folders.clone();
    for f in folders.iter_mut() {
        f.apps.retain(|s| exists(s));
    }
    folders.retain(|f| f.apps.len() >= 2);
    *folders != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(names: &[&str]) -> Vec<Folder> {
        names
            .iter()
            .enumerate()
            .filter(|(_, a)| a.len() >= 2)
            .map(|(i, a)| {
                let apps: Vec<String> = a.chars().map(|c| format!("app:{c}")).collect();
                Folder { name: format!("Folder {}", i + 1), apps }
            })
            .collect()
    }

    #[test]
    fn create_add_remove_and_dissolve() {
        let mut fs: Vec<Folder> = Vec::new();
        assert!(create(&mut fs, "app:a", "app:b"));
        assert_eq!(fs.len(), 1);
        assert_eq!(fs[0].apps, ["app:a", "app:b"]);
        assert!(add(&mut fs, 0, "app:c"));
        assert_eq!(fs[0].apps, ["app:a", "app:b", "app:c"]);
        // removing one from three keeps the folder
        assert!(remove(&mut fs, 0, "app:b"));
        assert_eq!(fs[0].apps, ["app:a", "app:c"]);
        // removing one from two dissolves the folder
        assert!(remove(&mut fs, 0, "app:a"));
        assert!(fs.is_empty());
        // adding an app that is already in a folder moves it and dissolves the emptied folder
        let mut fs = f(&["ab", "cd"]);
        assert!(add(&mut fs, 1, "app:a"));
        assert_eq!(fs.len(), 1);
        assert_eq!(fs[0].name, "Folder 2");
        assert!(fs[0].apps.contains(&"app:a".to_string()));
        assert!(fs[0].apps.contains(&"app:c".to_string()));
    }

    #[test]
    fn prune_removes_missing_apps_and_dissolves() {
        let mut fs = vec![
            Folder { name: "A".into(), apps: vec!["x".into(), "y".into()] },
            Folder { name: "B".into(), apps: vec!["x".into(), "y".into(), "z".into()] },
        ];
        assert!(prune(&mut fs, |s| s != "y"));
        assert_eq!(fs.len(), 1);
        assert_eq!(fs[0].name, "B");
        assert_eq!(fs[0].apps, ["x", "z"]);
        assert!(!prune(&mut fs, |_| true));
    }

    #[test]
    fn unique_names() {
        let mut fs = Vec::new();
        assert!(create(&mut fs, "a", "b"));
        assert_eq!(fs[0].name, "Folder");
        assert!(create(&mut fs, "c", "d"));
        assert_eq!(fs[1].name, "Folder 2");
    }
}
