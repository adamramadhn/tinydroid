//! Who takes addresses with a name of their own: on macOS only a program with a bundle can say that it does, and this is none. So nobody is asked, and nobody knocks.
pub fn claim(_names: &[String], _start: &[String]) -> Vec<String> { vec![] }
pub fn release(_names: &[String]) {}
pub fn listen(_data: &str) {}
pub fn come() -> Option<String> { None }
pub fn send(_data: &str, _u: &str) -> bool { false }
