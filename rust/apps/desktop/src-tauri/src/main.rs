// 配布版（release）では、コンソールの窓を出さない。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    snipsync_desktop_lib::run();
}
