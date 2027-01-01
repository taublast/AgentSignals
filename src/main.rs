// Release builds are a plain Windows app with no console window; debug builds keep the console
// for logs and panic messages.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `agentsignals mcp`: the MCP server on standard input and output, for agents' clients.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        agentsignals::mcp_bridge();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("hook") {
        agentsignals::hook(&std::env::args().nth(2).unwrap_or_default());
        return;
    }
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some("type") {
        std::process::exit(agentsignals::type_here(&std::env::args().nth(2).unwrap_or_default()));
    }
    if std::env::args().nth(1).as_deref() == Some("watch-inbox") {
        agentsignals::watch_inbox(&std::env::args().skip(2).collect::<Vec<_>>());
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("demo") {
        agentsignals::run_demo();
        return;
    }
    // Anything else is said and ends here: a second window is never what it asked for.
    if let Some(other) = std::env::args().nth(1) {
        agentsignals::say_usage(&other);
        return;
    }
    agentsignals::run();
}
