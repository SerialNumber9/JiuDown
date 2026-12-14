fn main() {
    println!("cargo:rerun-if-changed=resources/app.ico");
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("resources/app.ico");
        resource.compile().expect("compile icon resource");
    }
}
