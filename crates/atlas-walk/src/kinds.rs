//! Extension and file-name tables for kind of file (SDD 4.1 rule 4). Kept as
//! data in one place so they are easy to correct.

/// Documentation, by extension (lower case).
pub const DOC_EXT: &[&str] = &["md", "mdx", "markdown", "rst", "adoc", "txt"];
/// Documentation, by file name prefix when there is no extension, such as
/// `LICENSE-MIT` or `COPYING` (lower case).
pub const DOC_NAMES: &[&str] = &[
    "readme",
    "license",
    "licence",
    "copying",
    "changelog",
    "notice",
    "contributing",
    "authors",
];

/// Configuration and manifests, by extension.
pub const CONFIG_EXT: &[&str] = &[
    "json",
    "jsonc",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "xml",
    "lock",
    "properties",
    "tf",
];
/// Configuration, by whole file name (lower case).
pub const CONFIG_NAMES: &[&str] = &["dockerfile", "makefile", "cmakelists.txt"];

/// Data definitions, by extension.
pub const DATA_EXT: &[&str] = &["sql", "graphql", "gql", "proto", "prisma", "avsc"];
/// A folder with this name makes everything under it a data definition.
pub const DATA_DIRS: &[&str] = &["migrations"];

/// Assets, by extension.
pub const ASSET_EXT: &[&str] = &[
    // images
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "ico", "icns", "tif", "tiff", "avif", "heic",
    "psd", // audio and video
    "mp3", "wav", "ogg", "flac", "aac", "m4a", "mp4", "mov", "webm", "avi", "mkv",
    // fonts
    "ttf", "otf", "woff", "woff2", "eot", // 3D models and scenes
    "obj", "fbx", "gltf", "glb", "blend", "dae", "stl", "tscn", "tres", "unity", "prefab",
    // shaders
    "glsl", "hlsl", "wgsl", // archives
    "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "jar",
];
