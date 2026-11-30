fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Failed to compile Slint UI");

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "Ledge");
        res.set("FileDescription", "Ledge · 顶岛个人工作台");
        res.set("OriginalFilename", "ledge-native.exe");
        res.compile().expect("Failed to embed Windows icon resource");
    }
}
