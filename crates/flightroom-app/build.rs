// The Windows program's icon and details (Flightroom's own icon, as 3.x).
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("ProductName", "Flightroom 4.0 preview");
        res.set("FileDescription", "Flightroom 4.0 preview");
        res.compile().expect("Windows resources");
    }
}
