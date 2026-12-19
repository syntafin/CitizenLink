fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config)
        .expect("Slint UI konnte nicht kompiliert werden");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("images/app_icon.ico");
        res.compile()
            .expect("Windows-Icon-Ressource konnte nicht kompiliert werden");
    }
}
