//! The registration scripts the shells load: clap's for bash and fish, and one
//! of rbm's own for zsh. Each is a small stub that calls back into `rbm`.

use anyhow::Context;
use clap_complete::env::Shells;

use crate::cli::args::CompletionShell;
use crate::cli::error::{CliError, CliResult};

/// Environment variable that switches `rbm` into completion mode.
pub(super) const COMPLETE_ENV_VAR: &str = "RBM_COMPLETE";

/// Name of the completed command and of the completer process.
///
/// The completer is always looked up on `PATH` so generated scripts stay
/// independent of the build machine and of the install location.
pub(super) const BIN_NAME: &str = "rbm";

/// The registration script of zsh.
///
/// clap's script is not used for zsh because zsh only offers words that start
/// with what was typed, which would hide the loose matches. This one hands
/// the candidates to zsh with a matcher built from the typed word that accepts
/// each of them, as rbm has already matched and ranked them, and lays the
/// descriptions out the way `_describe` does.
const ZSH_SCRIPT: &str = r#"#compdef rbm

# Completion for rbm. The candidates come from rbm itself, which has already
# matched what was typed (exactly, then loosely) and ranked them, so only
# showing them is left.
function _rbm() {
  local -a lines dirs other
  local line value description
  lines=("${(@f)$(RBM_COMPLETE="zsh" rbm -- "${words[@]}" 2>/dev/null)}")
  (( ${#lines} )) || return
  for line in $lines; do
    value=${line%%$'\t'*}
    description=${line#*$'\t'}
    value=${value//\\/\\\\}
    value=${value//:/\\:}
    if [[ $value == */ ]]; then
      dirs+=(${value%/})
    elif [[ -n $description && $description != $line ]]; then
      other+=("$value:$description")
    else
      other+=("$value")
    fi
  done
  (( ${#dirs} )) && _rbm_show dirs -S / -r /
  (( ${#other} )) && _rbm_show other
}

# Offer the `value:description` entries of an array in the order they are in,
# then any further options for compadd. Where every candidate begins with what
# was typed, zsh's own matching finds the part they share. Otherwise a matcher
# says that anything may come before what was typed and that each letter after
# the first may sit anywhere further right, so that zsh drops none of them.
function _rbm_show() {
  local entries="$1" matcher='l:|=*' i
  local -a expl args matches displays
  local list sep width
  zstyle -s ":completion:${curcontext}:values" list-separator sep || sep=--
  zstyle -s ":completion:${curcontext}:values" max-matches-width width || width=$((COLUMNS/2))
  shift
  for (( i = 2; i <= ${#PREFIX}; i++ )); do
    matcher+=" r:?||\\${PREFIX[i]}=*"
  done
  if zstyle -T ":completion:${curcontext}:values" verbose; then
    compdescribe -I '' "$width" "$sep " expl "$entries" "$@" -V rbm
  else
    compdescribe -i '' "$width" "$entries" "$@" -V rbm
  fi
  while compdescribe -g list args matches displays; do
    local v begins=yes
    for v in "${matches[@]}"; do
      [[ $v == "$PREFIX"* ]] || begins=no
    done
    if [[ $begins == yes ]]; then
      compadd "${(@)args}" -d displays -a matches
    else
      compadd "${(@)args}" -M "$matcher" -d displays -a matches
    fi
  done
}

_rbm "$@"
"#;

/// Render the shell-native completion registration script for `shell`.
///
/// The script is architecture-independent and invokes `rbm` through `PATH`.
pub fn generate_registration(shell: CompletionShell) -> CliResult<String> {
    if shell == CompletionShell::Zsh {
        return Ok(ZSH_SCRIPT.to_string());
    }
    let shells = Shells::builtins();
    let Some(completer) = shells.completer(shell.as_str()) else {
        return Err(CliError::failure(format!(
            "unsupported completion shell '{}'",
            shell.as_str()
        )));
    };

    let mut buffer = Vec::new();
    completer
        .write_registration(COMPLETE_ENV_VAR, BIN_NAME, BIN_NAME, BIN_NAME, &mut buffer)
        .with_context(|| format!("failed to generate {} completion script", shell.as_str()))?;

    let script = String::from_utf8(buffer).with_context(|| {
        format!(
            "generated {} completion script was not valid UTF-8",
            shell.as_str()
        )
    })?;
    Ok(script)
}

/// The registration script for a shell named in `RBM_COMPLETE`.
pub(in crate::cli::completions::engine) fn registration(shell: &str) -> Option<String> {
    match shell {
        "zsh" => Some(ZSH_SCRIPT.to_string()),
        _ => {
            let shells = Shells::builtins();
            let completer = shells.completer(shell)?;
            let mut buffer = Vec::new();
            completer
                .write_registration(COMPLETE_ENV_VAR, BIN_NAME, BIN_NAME, BIN_NAME, &mut buffer)
                .ok()?;
            String::from_utf8(buffer).ok()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_scripts_call_the_completer_by_name() {
        for (shell, marker) in [
            (CompletionShell::Bash, "RBM_COMPLETE=\"bash\""),
            (CompletionShell::Zsh, "RBM_COMPLETE=\"zsh\""),
            (CompletionShell::Fish, "RBM_COMPLETE=fish"),
        ] {
            let script = generate_registration(shell).expect("registration script");
            assert!(
                script.contains(marker),
                "{shell:?} lacks {marker}:\n{script}"
            );
            // The stub must call back into `rbm` by name, never through a path.
            assert!(
                script.contains("\"rbm\" -- ") || script.contains(" rbm -- "),
                "{shell:?} must call rbm:\n{script}"
            );
            // Never bake the build machine's layout into a distributed file.
            assert!(
                !script.contains("/target/"),
                "{shell:?} leaked build path:\n{script}"
            );
        }
        assert!(
            generate_registration(CompletionShell::Zsh)
                .expect("zsh registration")
                .starts_with("#compdef rbm")
        );
    }

    #[test]
    fn zsh_matches_by_itself_where_every_candidate_begins_with_what_was_typed() {
        let script = generate_registration(CompletionShell::Zsh).expect("zsh registration");
        // Under the matcher, zsh extends what was typed as long as every candidate still
        // matches: `co` became `coon` where `completion` and `colcon` begin the same.
        assert!(
            script.contains(
                "if [[ $begins == yes ]]; then\n      compadd \"${(@)args}\" -d displays -a matches"
            ),
            "the zsh script lacks the matching of zsh itself:\n{script}"
        );
    }
}
