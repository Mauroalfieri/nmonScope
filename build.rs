// Incorpora l'icona nell'eseguibile Windows (risorsa .ico mostrata da Esplora file e barra delle applicazioni).
// Su macOS l'icona arriva dal bundle .app (scripts/bundle_macos.sh); la finestra la riceve a runtime (src/icon.rs).
fn main() {
    println!("cargo:rerun-if-changed=assets/icon/nmonscope.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon/nmonscope.ico");
            res.compile().expect("risorsa icona Windows non compilata");
        }
    }
}
