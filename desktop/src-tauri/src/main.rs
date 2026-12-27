// 发布构建不弹控制台窗口；GUI 的所有输出都走日志面板。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    bili_live_cut_gui_lib::run()
}
