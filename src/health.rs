//! What is wrong with a profile's sign-in, if anything.

use std::collections::HashMap;

use crate::claude::Status;
use crate::config::Config;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    SignedOut,
    /// Signed in to another account than the one this profile is for.
    OtherAccount,
    /// Another profile is already in this workspace.
    SameWorkspaceAs(String),
    OtherWorkspace,
}

impl Trouble {
    pub fn needs_login(&self) -> bool {
        matches!(self, Self::SignedOut | Self::OtherAccount)
    }
}

pub fn trouble(id: &str, config: &Config, statuses: &HashMap<String, Status>) -> Option<Trouble> {
    let profile = config.get(id)?;
    let seen = &statuses.get(id)?.identity;
    let Some(account) = &seen.account else { return Some(Trouble::SignedOut) };
    if profile.account.as_ref().is_some_and(|own| own != account) {
        return Some(Trouble::OtherAccount);
    }
    let is_at_home = profile.account.is_some() && profile.org == seen.org;
    if is_at_home {
        return None;
    }
    let twin = config.profiles.iter().find(|other| {
        other.id != id
            && statuses.get(&other.id).is_some_and(|s| s.identity.account == seen.account && s.identity.org == seen.org)
    });
    if let Some(twin) = twin {
        return Some(Trouble::SameWorkspaceAs(twin.name.clone()));
    }
    profile.org.is_some().then_some(Trouble::OtherWorkspace)
}

/// Remembers which account and workspace each profile is for, the first time it is seen there.
/// Returns whether anything was learned.
pub fn learn(config: &mut Config, statuses: &HashMap<String, Status>) -> bool {
    let mut learned = false;
    for i in 0..config.profiles.len() {
        if config.profiles[i].account.is_some() {
            continue;
        }
        let Some(seen) = statuses.get(&config.profiles[i].id).map(|s| s.identity.clone()) else { continue };
        if seen.account.is_none() || seen.org.is_none() {
            continue;
        }
        let taken = config.profiles.iter().any(|p| p.account == seen.account && p.org == seen.org);
        if !taken {
            config.profiles[i].account = seen.account;
            config.profiles[i].org = seen.org;
            learned = true;
        }
    }
    learned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::Identity;
    use crate::config::Profile;

    fn setup(seen: &[(&str, Option<(&str, &str)>)]) -> (Config, HashMap<String, Status>) {
        let profiles = seen
            .iter()
            .map(|(id, _)| Profile {
                id: (*id).into(),
                name: id.to_uppercase(),
                color: "#000000".into(),
                badge: None,
                data_dir: Some((*id).into()),
                cli_dir: (*id).into(),
                account: None,
                org: None,
            })
            .collect();
        let statuses = seen
            .iter()
            .map(|(id, who)| {
                let identity = Identity {
                    account: who.map(|(a, _)| a.into()),
                    org: who.map(|(_, o)| o.into()),
                    wants_new_sign_in: false,
                };
                ((*id).to_owned(), Status { is_running: true, identity, usage: None, cli: None })
            })
            .collect();
        (Config { profiles, ..Config::default() }, statuses)
    }

    #[test]
    fn each_profile_learns_its_own_workspace() {
        let (mut config, statuses) =
            setup(&[("me", Some(("p", "home"))), ("a", Some(("w", "one"))), ("b", Some(("w", "two")))]);
        assert!(learn(&mut config, &statuses));
        assert!(!learn(&mut config, &statuses));
        for id in ["me", "a", "b"] {
            assert_eq!(trouble(id, &config, &statuses), None, "{id}");
        }
    }

    #[test]
    fn a_second_window_in_the_same_workspace_is_noticed() {
        let (mut config, statuses) = setup(&[("a", Some(("w", "one"))), ("b", Some(("w", "one")))]);
        learn(&mut config, &statuses);
        assert_eq!(trouble("a", &config, &statuses), None);
        assert_eq!(trouble("b", &config, &statuses), Some(Trouble::SameWorkspaceAs("A".into())));
        assert_eq!(config.get("b").unwrap().account, None, "the wrong workspace is not learned");
    }

    #[test]
    fn a_wrong_account_is_noticed() {
        let (mut config, statuses) = setup(&[("me", Some(("p", "home"))), ("a", Some(("w", "one")))]);
        learn(&mut config, &statuses);
        let (_, mixed) = setup(&[("me", Some(("w", "one"))), ("a", Some(("w", "one")))]);
        assert_eq!(trouble("me", &config, &mixed), Some(Trouble::OtherAccount));
        assert_eq!(trouble("a", &config, &mixed), None);
    }

    #[test]
    fn only_a_window_nobody_is_signed_in_to_needs_a_login() {
        let (mut config, mut statuses) = setup(&[("a", None), ("b", Some(("w", "two")))]);
        learn(&mut config, &statuses);
        assert_eq!(trouble("a", &config, &statuses), Some(Trouble::SignedOut));
        assert!(Trouble::SignedOut.needs_login() && !Trouble::OtherWorkspace.needs_login());
        // Claude works on with its other tokens, for days if need be.
        statuses.get_mut("b").unwrap().identity.wants_new_sign_in = true;
        assert_eq!(trouble("b", &config, &statuses), None);
    }
}
