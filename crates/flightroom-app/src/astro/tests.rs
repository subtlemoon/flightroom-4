use super::*;

#[test]
fn edits_are_read_back() {
    let mut e = Edit::new(true).auto(true);
    Arc::make_mut(&mut e.look).strokes.push(Stroke { tool: Tool::Teal, pts: vec![[0.25, 0.5]], r: 0.05, strength: 0.5 });
    let t = serde_json::to_string(&e).unwrap();
    assert!(serde_json::from_str::<Edit>(&t).unwrap() == e);
    // From a newer or older version: what's missing is as it starts.
    assert!(serde_json::from_str::<Edit>(r#"{"steps":{"bg":true,"later":1}}"#).unwrap().steps.bg);
    assert_eq!(Edit::new(false).auto(false).steps.stretch, "none");
}

#[test]
fn knows_its_photos() {
    for (f, ok) in [("a.CR3", true), ("a.nef", true), ("a.fits", true), ("a.jpg", true), ("a.tif", true), ("a.psd", false), ("a.txt", false)] {
        assert_eq!(is_photo(Path::new(f)), ok, "{f}");
    }
}
