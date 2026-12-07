//! Which of the client's processes this is.

use crate::wide::{contains_ignore_ascii_case, eq_ignore_ascii_case, file_name};

/// What the core does in a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// `LeagueClientUx.exe`: CEF's browser process.
    Browser,
    /// `LeagueClientUxRender.exe` running a renderer.
    Renderer,
    /// Anything else, `rundll32` running the bootstrap included. The core
    /// does nothing there, and touches no CEF.
    Other,
}

const BROWSER: &str = "LeagueClientUx.exe";
const RENDERER: &str = "LeagueClientUxRender.exe";
const RENDERER_TYPE: &str = "--type=renderer";

/// The role of a process from its image's path and its command line.
/// `LeagueClientUxRender.exe` also runs the GPU and utility processes,
/// which the core stays out of.
pub(crate) fn role(image: &[u16], command_line: &[u16]) -> Role {
    let name = file_name(image);
    if eq_ignore_ascii_case(name, BROWSER) {
        Role::Browser
    } else if eq_ignore_ascii_case(name, RENDERER)
        && contains_ignore_ascii_case(command_line, RENDERER_TYPE)
    {
        Role::Renderer
    } else {
        Role::Other
    }
}

/// Whether a command line the browser launches starts a renderer.
pub(crate) fn starts_renderer(command_line: &[u16]) -> bool {
    contains_ignore_ascii_case(command_line, RENDERER)
        && contains_ignore_ascii_case(command_line, RENDERER_TYPE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    const FOLDER: &str = r"E:\Riot Games\League of Legends\";

    fn role_of(image: &str, command_line: &str) -> Role {
        role(&wide(&format!("{FOLDER}{image}")), &wide(command_line))
    }

    #[test]
    fn the_browser_is_known_by_its_image_alone() {
        assert_eq!(
            role_of("LeagueClientUx.exe", "\"LeagueClientUx.exe\" --app-port=1"),
            Role::Browser
        );
        assert_eq!(role_of("leagueclientux.EXE", ""), Role::Browser);
    }

    #[test]
    fn a_renderer_is_the_render_image_with_the_renderer_type() {
        let renderer = "LeagueClientUxRender.exe --type=renderer --lang=en-US";
        assert_eq!(
            role_of("LeagueClientUxRender.exe", renderer),
            Role::Renderer
        );
        let gpu = "LeagueClientUxRender.exe --type=gpu-process";
        assert_eq!(role_of("LeagueClientUxRender.exe", gpu), Role::Other);
    }

    #[test]
    fn every_other_process_is_left_alone() {
        let bootstrap =
            r#"rundll32 "C:\Program Files\Pengu Loader\core.dll", #6000 LeagueClientUx.exe"#;
        assert_eq!(
            role(&wide(r"C:\Windows\System32\rundll32.exe"), &wide(bootstrap)),
            Role::Other
        );
        assert_eq!(role_of("LeagueClient.exe", "--type=renderer"), Role::Other);
        assert_eq!(role_of("LeagueClientUx.exe.bak", ""), Role::Other);
    }

    #[test]
    fn the_browser_launches_renderers_and_other_helpers() {
        let renderer =
            r#""E:\Riot Games\League of Legends\LeagueClientUxRender.exe" --type=renderer"#;
        assert!(starts_renderer(&wide(renderer)));
        let utility =
            r#""E:\Riot Games\League of Legends\LeagueClientUxRender.exe" --type=utility"#;
        assert!(!starts_renderer(&wide(utility)));
        assert!(!starts_renderer(&wide("cmd.exe /c --type=renderer")));
    }
}
