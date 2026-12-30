use super::*;

#[test]
fn the_banner_says_where_to_connect() {
    assert_eq!(
        address_of("hwire serve 10.77.77.2 54321\n"),
        Some(SocketAddrV4::new(Ipv4Addr::new(10, 77, 77, 2), 54321))
    );
}

#[test]
fn anything_else_on_stdout_is_not_a_banner() {
    assert_eq!(address_of(""), None);
    assert_eq!(address_of("Last login: Tue Aug 18\n"), None);
    assert_eq!(address_of("hwire serve 10.77.77.2\n"), None);
    assert_eq!(address_of("hwire serve nowhere 54321\n"), None);
}

#[test]
fn the_remote_command_survives_a_minimal_login_path() {
    assert_eq!(remote_bin(&[]), "/home/peer/dotfiles/.bin");
    assert_eq!(
        remote_bin(&[("DOTFILES_COMPILED_BIN_DIR", "/srv/bin")]),
        "/srv/bin"
    );
}

fn remote_bin(variables: &[(&str, &str)]) -> String {
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("{REMOTE_PATH}/usr/bin/env")])
        .env_clear()
        .env("HOME", "/home/peer")
        .env("PATH", "/usr/bin:/bin")
        .envs(variables.iter().copied())
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("PATH="))
        .and_then(|path| path.split(':').next())
        .unwrap()
        .to_string()
}
