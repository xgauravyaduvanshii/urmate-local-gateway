// ulg-helper — MIT (c) Gaurav Kumar Yadav, urmate.tech
// Scaffold entry point: prints identity + target and exits. Real helper
// modes (child-process runner, protocol bridge) land behind explicit
// subcommands with their own tests; see native/README.md.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("ulg-helper {}", env!("CARGO_PKG_VERSION"));
        }
        Some("ping") => {
            println!("gateway target: {}", ulg_helper::GATEWAY_ADDR);
        }
        _ => {
            eprintln!("usage: ulg-helper [--version|ping]");
            std::process::exit(2);
        }
    }
}
