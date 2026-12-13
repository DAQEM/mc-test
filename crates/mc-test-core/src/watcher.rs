use regex::Regex;
use std::sync::OnceLock;

/// Fatal JVM / Mixin / ModLoader signatures that should immediately fail a startup
/// instead of waiting for the full startup timeout.
const FATAL_PATTERNS: &[&str] = &[
    r"org\.spongepowered\.asm\.mixin\.transformer\.throwables\.MixinApplyError",
    r"org\.spongepowered\.asm\.mixin\.transformer\.throwables\.InvalidMixinException",
    r"org\.spongepowered\.asm\.mixin\.throwables\.MixinError",
    r"net\.neoforged\.fml\.ModLoadingException",
    r"net\.fabricmc\.loader\.impl\.FormattedException",
    r"Encountered an unexpected exception",
    r"Failed to start the minecraft server",
    r"---- Minecraft Crash Report ----",
    r"java\.lang\.UnsatisfiedLinkError",
    r"java\.lang\.BootstrapMethodError",
    r#"Exception in thread "main""#,
    r"FAILURE: Build failed with an exception\.",
];

fn fatal_regexes() -> &'static Vec<Regex> {
    static COMPILED: OnceLock<Vec<Regex>> = OnceLock::new();
    COMPILED.get_or_init(|| {
        FATAL_PATTERNS
            .iter()
            .filter_map(|p| Regex::new(p).ok())
            .collect()
    })
}

/// Returns the matching fatal pattern description if `line` indicates an unrecoverable startup crash.
pub fn detect_fatal_line(line: &str) -> Option<&'static str> {
    for (idx, re) in fatal_regexes().iter().enumerate() {
        if re.is_match(line) {
            return Some(FATAL_PATTERNS[idx]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_mixin_and_fml_crashes() {
        assert!(detect_fatal_line("Caused by: org.spongepowered.asm.mixin.transformer.throwables.MixinApplyError: foo").is_some());
        assert!(detect_fatal_line("net.neoforged.fml.ModLoadingException: Mod arc failed").is_some());
        assert!(detect_fatal_line("[main/INFO]: Done (2.14s)! For help, type \"help\"").is_none());
    }
}
