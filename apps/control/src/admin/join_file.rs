//! The file a player runs once to put this realm into the gateway list of their own Diablo II. It
//! runs on strangers' computers: only text that passes the allow lists below may reach it.

use axum::extract::Query;
use axum::extract::rejection::QueryRejection;
use axum::http::header;
use axum::response::IntoResponse;
use serde::Deserialize;

use super::Failure;
use super::settings::is_player_address;

const FILE_NAME: &str = "Join Sanctuary.cmd";
const MAX_HOST_LEN: usize = 253;
const MAX_HOST_LABEL_LEN: usize = 63;
const MAX_NAME_LEN: usize = 31;
/// Battle.net's own entries: a realm named like one would take its address over.
const BATTLE_NET_NAMES: [&str; 4] = ["U.S. West", "U.S. East", "Asia", "Europe"];

/// Where the script looks. Only the tests use other places than [`PLAYER`].
struct Places<'a> {
    battle_net: &'a str,
    diablo: &'a str,
    processes: &'a [&'a str],
}

const PLAYER: Places<'static> = Places {
    battle_net: r"HKCU:\Software\Battle.net\Configuration",
    diablo: r"HKCU:\Software\Blizzard Entertainment\Diablo II",
    processes: &["Game", "Diablo II"],
};

/// The Windows PowerShell part, one statement or block edge per line. It may hold neither `"` nor
/// `%`, which `cmd.exe` would act on. The list it makes for a player without one is the one the
/// game writes itself: version, chosen entry, then address, time zone and name of each.
const SCRIPT: &str = r"$ErrorActionPreference = 'Stop';
$address = '{address}';
$name = '{name}';
$key = '{battle_net}';
$value = 'Diablo II Battle.net gateways';
try {
  if (Get-Process -Name {processes} -ErrorAction SilentlyContinue) {
    Write-Host 'Diablo II seems to be running. Close it, then press a key here.';
    & $env:ComSpec /d /c pause;
  };
  $list = $null;
  if (Test-Path -LiteralPath $key) { $list = (Get-ItemProperty -LiteralPath $key).$value };
  if ($null -eq $list) {
    $list = '1009', '01',
      'uswest.battle.net', '8', 'U.S. West',
      'useast.battle.net', '6', 'U.S. East',
      'asia.battle.net', '-9', 'Asia',
      'europe.battle.net', '-1', 'Europe';
  };
  if ($list -isnot [array] -or $list.Count -lt 2 -or
      ($list.Count - 2) / 3 -ne [math]::Floor(($list.Count - 2) / 3) -or
      $list[0] -notmatch '^\d{1,9}$' -or [int]$list[0] -lt 1000 -or $list[1] -notmatch '^\d\d$') {
    Write-Host 'Your gateway list is damaged or very old, so nothing was changed.';
    Write-Host ('In the Registry Editor, delete the value ' + $value + ' under ' + $key);
    Write-Host 'Then start Diablo II once, close it, and run this file again.';
    exit 1;
  };
  $found = $false;
  for ($i = 2; $i -lt $list.Count; $i += 3) {
    if ($list[$i + 2] -eq $name) { $list[$i] = $address; $found = $true };
  };
  if (-not $found) {
    if (($list.Count - 2) / 3 -ge 99) {
      Write-Host 'Your gateway list is full with 99 entries, so nothing was changed.';
      exit 1;
    };
    $list += $address, '0', $name;
  };
  if (-not (Test-Path -LiteralPath $key)) { $null = New-Item -Path $key -Force };
  $null = New-ItemProperty -LiteralPath $key -Name $value -PropertyType MultiString -Force
    -Value ([string[]]$list);
  Write-Host ('Done: ' + $name + ' is in the gateway list of your Diablo II.');
  Write-Host ('Start Diablo II, click Gateway, choose ' + $name + ', then Battle.net,');
  Write-Host 'and create an account.';
  if (Get-ItemProperty -LiteralPath '{diablo}' -Name 'BNETIP' -ErrorAction SilentlyContinue) {
    Write-Host 'BUT the value BNETIP exists, so the game ignores the gateway list.';
    Write-Host ('Delete BNETIP in the Registry Editor under ' + '{diablo}');
  };
  if (Get-ItemProperty -LiteralPath $key -Name 'Override Battle.net gateways'
      -ErrorAction SilentlyContinue) {
    Write-Host 'BUT the value Override Battle.net gateways exists, so the game uses that';
    Write-Host ('list instead. Delete it in the Registry Editor under ' + $key);
  };
} catch {
  Write-Host ('It did not work: ' + $_.Exception.Message);
  exit 1;
}";

/// PowerShell joins the lines back with spaces, so a statement that goes on in the next line needs
/// nothing more.
const BATCH: &str = r#"@echo off
setlocal DisableDelayedExpansion
rem  Join {name}
rem
rem  What it does: adds the Diablo II realm "{name}" at {address}
rem  to the gateway list of your Diablo II, next to Battle.net's gateways.
rem  What it changes: one registry value of your own Windows account,
rem    HKEY_CURRENT_USER\Software\Battle.net\Configuration
rem    Diablo II Battle.net gateways
rem  It needs no administrator rights and downloads nothing.
rem  To undo it: in the Registry Editor, open that value and delete the three
rem  lines of this realm: its address, the 0 below it and its name.
title Join {name}
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command ^
{command}
set "result=%errorlevel%"
if not "%result%"=="0" echo Your gateway list was not changed.
echo.
echo Press any key to close this window.
pause >nul
exit /b %result%
"#;

#[derive(Deserialize)]
pub(super) struct Wanted {
    address: String,
    name: String,
}

pub(super) async fn download(
    wanted: Result<Query<Wanted>, QueryRejection>,
) -> Result<impl IntoResponse, Failure> {
    let Query(wanted) = wanted.map_err(|_| Failure::Invalid(None))?;
    let address = wanted.address.trim();
    if !is_address(address) {
        return Err(Failure::Invalid(Some("address")));
    }
    let name = wanted.name.trim();
    if !is_name(name) {
        return Err(Failure::Invalid(Some("name")));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{FILE_NAME}\""),
            ),
        ],
        join_file(address, name, &PLAYER),
    ))
}

/// An IPv4 address or a host name; the 1.14d client knows no IPv6.
fn is_address(text: &str) -> bool {
    if text.len() > MAX_HOST_LEN {
        return false;
    }
    // The client reads whatever starts with a digit as an IPv4 address and never looks it up.
    if text.starts_with(|first: char| first.is_ascii_digit()) {
        return is_player_address(text);
    }
    text.split('.').all(|label| {
        (1..=MAX_HOST_LABEL_LEN).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn is_name(text: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&text.len())
        && text.trim() == text
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_.".contains(&b))
        && !BATTLE_NET_NAMES
            .iter()
            .any(|taken| taken.eq_ignore_ascii_case(text))
}

/// The file's text, with the line ends `cmd.exe` expects. `address` and `name` must have passed
/// the checks above.
fn join_file(address: &str, name: &str, places: &Places<'_>) -> String {
    let processes: Vec<_> = places
        .processes
        .iter()
        .map(|process| format!("'{process}'"))
        .collect();
    let script = SCRIPT
        .replace("{address}", address)
        .replace("{name}", name)
        .replace("{battle_net}", places.battle_net)
        .replace("{diablo}", places.diablo)
        .replace("{processes}", &processes.join(","));
    // Every line is its own quoted piece, so `cmd.exe` takes nothing in it as its own.
    let command: Vec<_> = script.lines().map(|line| format!(" \"{line}\"")).collect();
    BATCH
        .replace("{address}", address)
        .replace("{name}", name)
        .replace("{command}", &command.join(" ^\n"))
        .replace('\n', "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_the_client_can_use_are_accepted() {
        let long_label = "a".repeat(MAX_HOST_LABEL_LEN + 1);
        let long_name = ["abcdefgh"; 30].join(".");
        for good in [
            "203.0.113.7",
            "127.0.0.1",
            "realm.example.org",
            "my-pc",
            "a1.b2",
        ] {
            assert!(is_address(good), "{good}");
        }
        for bad in [
            "",
            " ",
            "0.0.0.0",
            "1.2.3",
            "256.1.1.1",
            "010.0.0.1",
            "::1",
            "fe80::1",
            // The client would take these for numbers and fail.
            "3d.example.org",
            "1realm",
            "host:6112",
            "a..b",
            ".a",
            "a.",
            "-a",
            "a-",
            "a b",
            "a_b",
            "a'b",
            "a\"b",
            "a%PATH%",
            "a^b",
            "a&calc",
            "a|b",
            "a<b",
            "a>b",
            "a!b",
            "a\nb",
            "a\r\nb",
            "$(calc)",
            "a`b",
            "a;b",
            "a\\b",
            "a/b",
            "bücher.example",
            "ａ.example",
            &long_label,
            &long_name,
        ] {
            assert!(!is_address(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_harmless_names_are_accepted() {
        let longest = "n".repeat(MAX_NAME_LEN);
        let too_long = "n".repeat(MAX_NAME_LEN + 1);
        for good in ["Sanctuary", "My realm_2.0 - home", &longest] {
            assert!(is_name(good), "{good}");
        }
        for bad in [
            "",
            " ",
            " a",
            "a ",
            &too_long,
            "a'b",
            "a\"b",
            "a%b",
            "a^b",
            "a&b",
            "a|b",
            "a<b",
            "a>b",
            "a!b",
            "a(b)",
            "a\nb",
            "a\r\nb",
            "a\0b",
            "$(calc)",
            "$x",
            "a`b",
            "a;b",
            "a\\b",
            "Café",
            "’quoted’",
            "europe",
            "U.S. East",
        ] {
            assert!(!is_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_file_is_plain_ascii_with_windows_line_ends() {
        let file = join_file("203.0.113.7", "Sanctuary", &PLAYER);
        assert!(file.is_ascii());
        assert_eq!(file.matches('\n').count(), file.matches("\r\n").count());
        assert!(!SCRIPT.contains(['"', '%']));
    }

    /// Runs the real file with `cmd.exe`, against a registry key of its own.
    #[cfg(windows)]
    mod on_windows {
        use std::fs;
        use std::process::{Command, Stdio};
        use std::time::{SystemTime, UNIX_EPOCH};

        use super::super::*;

        const VALUE: &str = "Diablo II Battle.net gateways";
        const BATTLE_NET: [&str; 14] = [
            "1009",
            "01",
            "uswest.battle.net",
            "8",
            "U.S. West",
            "useast.battle.net",
            "6",
            "U.S. East",
            "asia.battle.net",
            "-9",
            "Asia",
            "europe.battle.net",
            "-1",
            "Europe",
        ];

        struct Player {
            /// Under `HKEY_CURRENT_USER`, deleted when the test ends, however it ends.
            root: String,
        }

        impl Drop for Player {
            fn drop(&mut self) {
                reg(&["delete", &format!(r"HKCU\{}", self.root), "/f"]);
            }
        }

        fn reg(arguments: &[&str]) -> Option<String> {
            let output = Command::new("reg.exe").args(arguments).output().unwrap();
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
        }

        impl Player {
            fn new() -> Self {
                let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
                Self {
                    root: format!(
                        r"Software\SanctuaryTest-{}-{}",
                        std::process::id(),
                        unique.as_nanos()
                    ),
                }
            }

            fn key(&self) -> String {
                format!(r"HKCU\{}\Battle.net\Configuration", self.root)
            }

            fn set_list(&self, lines: &[&str]) {
                let data = lines.join(r"\0");
                let key = self.key();
                reg(&[
                    "add",
                    &key,
                    "/v",
                    VALUE,
                    "/t",
                    "REG_MULTI_SZ",
                    "/d",
                    &data,
                    "/f",
                ])
                .unwrap();
            }

            fn list(&self) -> Option<Vec<String>> {
                let output = reg(&["query", &self.key(), "/v", VALUE])?;
                let data = output.split_once("REG_MULTI_SZ")?.1.trim();
                Some(data.split(r"\0").map(str::to_owned).collect())
            }

            /// Runs the file from a folder whose name has a space and a letter outside ASCII.
            fn run(&self, address: &str, process: &str) -> (bool, String) {
                let battle_net = format!(r"HKCU:\{}\Battle.net\Configuration", self.root);
                let diablo = format!(r"HKCU:\{}\Diablo II", self.root);
                let processes = [process];
                let places = Places {
                    battle_net: &battle_net,
                    diablo: &diablo,
                    processes: &processes,
                };
                let folder = tempfile::tempdir().unwrap();
                let downloads = folder.path().join("Téléchargements and more");
                fs::create_dir(&downloads).unwrap();
                let file = downloads.join(FILE_NAME);
                fs::write(&file, join_file(address, "My Realm", &places)).unwrap();
                // With nothing to read, every "press a key" goes on by itself.
                let output = Command::new("cmd.exe")
                    .args(["/d", "/c"])
                    .arg(&file)
                    .stdin(Stdio::null())
                    .output()
                    .unwrap();
                let said = String::from_utf8_lossy(&output.stdout).into_owned();
                (output.status.success(), said)
            }
        }

        const NOT_RUNNING: &str = "sanctuary-no-such-process";

        #[test]
        fn a_player_gets_the_entry_once_and_keeps_everything_else() {
            let player = Player::new();

            // No list yet, and the game seems to run.
            let test_program = std::env::current_exe().unwrap();
            let running = test_program.file_stem().unwrap().to_str().unwrap();
            let (done, said) = player.run("203.0.113.7", running);
            assert!(done, "{said}");
            assert!(said.contains("seems to be running"), "{said}");
            let mut expected: Vec<&str> = BATTLE_NET.to_vec();
            expected.extend(["203.0.113.7", "0", "My Realm"]);
            assert_eq!(player.list().unwrap(), expected, "{said}");

            // Again, then with another address.
            let (done, said) = player.run("203.0.113.7", NOT_RUNNING);
            assert!(done && !said.contains("seems to be running"), "{said}");
            assert_eq!(player.list().unwrap(), expected);
            let (done, said) = player.run("realm.example.org", NOT_RUNNING);
            assert!(done && !said.contains("BNETIP"), "{said}");
            expected[14] = "realm.example.org";
            assert_eq!(player.list().unwrap(), expected);

            // The player's own order and choice stay.
            player.set_list(&[
                "2000",
                "02",
                "old.example",
                "1",
                "my realm",
                "other",
                "5",
                "Other",
            ]);
            let (done, said) = player.run("203.0.113.7", NOT_RUNNING);
            assert!(done, "{said}");
            assert_eq!(
                player.list().unwrap(),
                [
                    "2000",
                    "02",
                    "203.0.113.7",
                    "1",
                    "my realm",
                    "other",
                    "5",
                    "Other"
                ]
            );

            let diablo = format!(r"HKCU\{}\Diablo II", player.root);
            reg(&["add", &diablo, "/v", "BNETIP", "/d", "192.0.2.1", "/f"]).unwrap();
            let (done, said) = player.run("203.0.113.7", NOT_RUNNING);
            assert!(done && said.contains("BNETIP exists"), "{said}");
            assert!(
                reg(&["query", &diablo, "/v", "BNETIP"])
                    .unwrap()
                    .contains("192.0.2.1")
            );
        }

        #[test]
        fn a_list_that_cannot_be_added_to_stays_as_it_is() {
            let player = Player::new();
            let mut full = vec!["1009", "01"];
            full.extend([["a.example", "0", "A"]; 99].concat());
            for (list, told) in [
                (&["1009", "01", "a.example", "0"][..], "damaged"),
                (&["999", "01", "a.example", "0", "A"][..], "damaged"),
                (&["x", "01"][..], "damaged"),
                (&full[..], "full"),
            ] {
                player.set_list(list);
                let (done, said) = player.run("203.0.113.7", NOT_RUNNING);
                assert!(!done, "{said}");
                assert!(
                    said.contains(told) && said.contains("not changed"),
                    "{said}"
                );
                assert!(!said.contains("Done"), "{said}");
                assert_eq!(player.list().unwrap(), list, "{said}");
            }

            // Not a list at all.
            reg(&[
                "add",
                &player.key(),
                "/v",
                VALUE,
                "/t",
                "REG_SZ",
                "/d",
                "1009",
                "/f",
            ])
            .unwrap();
            let (done, said) = player.run("203.0.113.7", NOT_RUNNING);
            assert!(!done && said.contains("damaged"), "{said}");
        }
    }
}
