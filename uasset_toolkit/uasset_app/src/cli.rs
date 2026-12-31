//! UAssetTool's command line: runs the UAssetTool.dll beside this program in a process of its own, so a crash or a stop never reaches the app
use std::ffi::{c_char, c_int, CString};

type Main = unsafe extern "C" fn(c_int, *const *const c_char) -> c_int;

fn run() -> Result<c_int, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dll = me.with_file_name(if cfg!(windows) { "UAssetTool.dll" } else { "UAssetTool.so" });
    // an argument from the system never holds a null
    let args: Vec<CString> = std::env::args_os().skip(1).filter_map(|a| CString::new(a.to_string_lossy().into_owned()).ok()).collect();
    // .NET's server collector, which adapts its memory: long extracts allocate a lot, and this process does nothing else
    for (name, value) in [("DOTNET_gcServer", "1"), ("DOTNET_GCDynamicAdaptationMode", "1")] {
        if std::env::var_os(name).is_none() {
            std::env::set_var(name, value);
        }
    }
    let pointers: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    // SAFETY: the library ships with this program, uat_main has this signature, and the arguments live through the call
    unsafe {
        let library = libloading::Library::new(&dll).map_err(|e| format!("{} could not be loaded ({e})", dll.display()))?;
        let main: libloading::Symbol<Main> = library.get(b"uat_main\0").map_err(|_| format!("{} is from another version", dll.display()))?;
        let code = main(pointers.len() as c_int, pointers.as_ptr());
        std::mem::forget(library); // the .NET runtime inside cannot be unloaded
        Ok(code)
    }
}

fn main() {
    std::process::exit(run().unwrap_or_else(|e| {
        eprintln!("Error: {e}");
        1
    }))
}
