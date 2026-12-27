// SPDX-License-Identifier: MIT OR Apache-2.0
//! The style and the pictures of the window go into the program: it reads no file of its own when it runs.
fn main() {
    glib_build_tools::compile_resources(&["data"], "data/resources.xml", "panpak.gresource");
}
