#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Started by another app as its connection to GLASSROOM: no window, no database, no log
    if std::env::args().nth(1).as_deref() == Some("--mcp-stdio") {
        glassroom_lib::connect_stdio();
    }
    glassroom_lib::run()
}
