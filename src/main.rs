// Release builds are a plain Windows app with no console window; debug builds keep the console
// for logs and panic messages.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `agentsignals mcp`: the MCP server on standard input and output, for agents' clients.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        agentsignals::mcp_bridge();
        return;
    }
    agentsignals::run();
}
