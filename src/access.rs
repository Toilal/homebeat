//! Who may come in from the internet: the password of the home, and the devices signed in.

use std::{
    fmt,
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, Instant},
};

use ring::{
    digest::{SHA256, digest},
    pbkdf2::{self, PBKDF2_HMAC_SHA256},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Mutex, Semaphore},
    task::spawn_blocking,
};

use crate::home::Home;

/// About two seconds of the Pi for each password tried.
const ROUNDS: NonZeroU32 = NonZeroU32::new(if cfg!(test) { 10 } else { 600_000 }).unwrap();
/// Wrong passwords in a row before the next ones have to wait
const TRIES: u32 = 5;
const FIRST_WAIT: Duration = Duration::from_secs(60);
/// Times the wait doubles, at most: up to about an hour
const DOUBLINGS: u32 = 6;
const LONGEST_WAIT: Duration = Duration::from_secs(3600);
/// Tries at once, the one looked at included: each holds what was typed until its turn.
const AT_ONCE: usize = 8;
/// When there are more
const BUSY: Duration = Duration::from_secs(10);

/// The password of the home, which cannot be read back.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub struct Password {
    rounds: NonZeroU32,
    salt: [u8; 16],
    hash: [u8; 32],
}

impl Password {
    /// Takes a while.
    pub fn new(typed: &str) -> Result<Self, String> {
        let (salt, mut hash) = (random()?, [0; 32]);
        pbkdf2::derive(
            PBKDF2_HMAC_SHA256,
            ROUNDS,
            &salt,
            typed.as_bytes(),
            &mut hash,
        );
        Ok(Self {
            rounds: ROUNDS,
            salt,
            hash,
        })
    }

    pub fn can_be(typed: &str) -> bool {
        (12..=200).contains(&typed.chars().count())
    }

    /// Takes a while.
    fn is(&self, typed: &str) -> bool {
        let typed = typed.as_bytes();
        pbkdf2::verify(
            PBKDF2_HMAC_SHA256,
            self.rounds,
            &self.salt,
            typed,
            &self.hash,
        )
        .is_ok()
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(…)")
    }
}

/// What is kept of the key a device holds, which it cannot be found from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(pub [u8; 32]);

impl Key {
    pub fn of(held: &str) -> Self {
        let mut key = [0; 32];
        key.copy_from_slice(digest(&SHA256, held.as_bytes()).as_ref());
        Self(key)
    }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "the system gives no random number")?;
    Ok(bytes)
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    Wrong,
    /// Too many wrong ones: how long before another is looked at
    Wait(Duration),
    Failed(String),
}

pub struct Access {
    home: Arc<Home>,
    /// Held while a password is checked: one at a time, or tries would fill the processor.
    tries: Arc<Mutex<Tries>>,
    /// How many more can wait for it
    turns: Arc<Semaphore>,
    first_wait: Duration,
}

#[derive(Default)]
struct Tries {
    /// Another password starts afresh.
    of: Option<Password>,
    wrong: u32,
    until: Option<Instant>,
}

impl Access {
    pub fn new(home: Arc<Home>) -> Self {
        Self {
            home,
            tries: Arc::default(),
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            first_wait: FIRST_WAIT,
        }
    }

    /// Gives what the device has to hold from now on.
    pub async fn sign_in(&self, typed: String) -> Result<String, Refused> {
        let turn = self.turns.clone().try_acquire_owned();
        let turn = turn.map_err(|_| Refused::Wait(BUSY))?;
        let (home, tries, first_wait) = (self.home.clone(), self.tries.clone(), self.first_wait);
        // Goes on when the device leaves: the try counts, and the next one waits for its end.
        let trying = tokio::spawn(async move {
            let _turn = turn;
            let mut tries = tries.lock_owned().await;
            let password = home.settings().password;
            if tries.of != password {
                *tries = Tries {
                    of: password,
                    ..Tries::default()
                };
            }
            let left = tries
                .until
                .map(|until| until.saturating_duration_since(Instant::now()));
            if let Some(left) = left.filter(|left| !left.is_zero()) {
                return Err(Refused::Wait(left));
            }
            let checked = spawn_blocking(move || check(&home, &typed)).await;
            let checked = checked.unwrap_or_else(|error| Err(Refused::Failed(error.to_string())));
            match checked {
                Ok(_) => (tries.wrong, tries.until) = (0, None),
                Err(Refused::Wrong) => {
                    tries.wrong += 1;
                    if let Some(more) = tries.wrong.checked_sub(TRIES) {
                        let wait = first_wait * 2_u32.pow(more.min(DOUBLINGS));
                        tries.until = Some(Instant::now() + wait.min(LONGEST_WAIT));
                    }
                }
                Err(_) => {}
            }
            checked
        });
        trying
            .await
            .unwrap_or_else(|error| Err(Refused::Failed(error.to_string())))
    }
}

fn check(home: &Home, typed: &str) -> Result<String, Refused> {
    let password = home.settings().password.ok_or(Refused::Wrong)?;
    if !Password::can_be(typed) || !password.is(typed) {
        return Err(Refused::Wrong);
    }
    let held: [u8; 32] = random().map_err(Refused::Failed)?;
    let held: String = held.iter().map(|byte| format!("{byte:02x}")).collect();
    let still_right = home.sign_in(&password, Key::of(&held));
    match still_right.map_err(Refused::Failed)? {
        true => Ok(held),
        false => Err(Refused::Wrong),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{Store, home::tests::home, settings::Settings};

    pub const PASSWORD: &str = "correct horse battery";

    pub fn with_password(home: &Home) {
        let password = Some(Password::new(PASSWORD).unwrap());
        home.save_settings(Settings {
            password,
            ..home.settings()
        })
        .unwrap();
    }

    /// One that takes a while to check, and that nothing typed is.
    pub fn with_slow_password(home: &Home) {
        let password = Password {
            rounds: NonZeroU32::new(300_000).unwrap(),
            ..Password::new(PASSWORD).unwrap()
        };
        home.save_settings(Settings {
            password: Some(password),
            ..home.settings()
        })
        .unwrap();
    }

    fn access(first_wait: Duration) -> Access {
        let home = Arc::new(home());
        with_password(&home);
        Access {
            first_wait,
            ..Access::new(home)
        }
    }

    async fn try_with(access: &Access, typed: &str) -> Result<String, Refused> {
        access.sign_in(typed.to_owned()).await
    }

    #[tokio::test]
    async fn the_right_password_signs_a_device_in_until_there_is_another() {
        let access = access(FIRST_WAIT);
        for wrong in ["", "wrong", "correct horse batterY", &"a".repeat(1000)] {
            assert_eq!(try_with(&access, wrong).await, Err(Refused::Wrong));
        }
        let first = try_with(&access, PASSWORD).await.unwrap();
        let second = try_with(&access, PASSWORD).await.unwrap();
        assert_ne!(first, second);
        assert_eq!(first.len(), 64);
        for held in [&first, &second] {
            assert!(access.home.last_use(Key::of(held)).is_some());
        }
        assert!(access.home.last_use(Key::of("other")).is_none());

        access.home.save_settings(access.home.settings()).unwrap();
        assert!(access.home.last_use(Key::of(&first)).is_some());
        with_password(&access.home);
        assert!(access.home.last_use(Key::of(&first)).is_none());
    }

    #[tokio::test]
    async fn neither_the_password_nor_what_a_device_holds_is_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("homebeat.db");
        let home = Arc::new(Home::new(Store::open(&file).unwrap()).unwrap());
        with_password(&home);
        let held = Access::new(home.clone())
            .sign_in(PASSWORD.to_owned())
            .await
            .unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let holds = |part: &[u8]| bytes.windows(part.len()).any(|found| found == part);
        assert!(holds(&Key::of(&held).0), "the device is not in the file");
        assert!(!holds(PASSWORD.as_bytes()));
        assert!(!holds(held.as_bytes()));
    }

    #[tokio::test]
    async fn wrong_passwords_in_a_row_make_the_next_ones_wait_longer_and_longer() {
        let access = access(Duration::from_millis(200));
        for _ in 0..TRIES {
            assert_eq!(try_with(&access, "wrong").await, Err(Refused::Wrong));
        }
        let refused = try_with(&access, PASSWORD).await;
        assert!(matches!(refused, Err(Refused::Wait(_))), "{refused:?}");
        tokio::time::sleep(access.first_wait).await;
        assert_eq!(try_with(&access, "wrong").await, Err(Refused::Wrong));
        let Err(Refused::Wait(left)) = try_with(&access, PASSWORD).await else {
            panic!("it does not wait");
        };
        assert!(left > access.first_wait, "{left:?}");
        tokio::time::sleep(left).await;
        try_with(&access, PASSWORD).await.unwrap();
        assert_eq!(try_with(&access, "wrong").await, Err(Refused::Wrong));
        try_with(&access, PASSWORD).await.unwrap();
    }

    #[tokio::test]
    async fn a_try_counts_even_when_its_device_leaves() {
        let access = access(FIRST_WAIT);
        for _ in 0..TRIES {
            let left = tokio::time::timeout(Duration::ZERO, try_with(&access, "wrong"));
            let _ = left.await;
        }
        let refused = try_with(&access, PASSWORD).await;
        assert!(matches!(refused, Err(Refused::Wait(_))), "{refused:?}");
    }

    #[tokio::test]
    async fn tries_do_not_pile_up_behind_devices_that_left() {
        let access = access(FIRST_WAIT);
        let checking = access.tries.lock().await;
        for _ in 0..AT_ONCE {
            let left = tokio::time::timeout(Duration::ZERO, try_with(&access, PASSWORD));
            assert!(left.await.is_err(), "it does not wait");
        }
        for _ in 0..3 {
            let refused = tokio::time::timeout(BUSY, try_with(&access, PASSWORD));
            assert_eq!(refused.await, Ok(Err(Refused::Wait(BUSY))));
        }
        drop(checking);
        drop(access.turns.acquire_many(8).await.unwrap());
        try_with(&access, PASSWORD).await.unwrap();
    }

    #[tokio::test]
    async fn another_password_is_not_made_to_wait_for_the_one_before() {
        let access = access(FIRST_WAIT);
        for _ in 0..TRIES {
            assert_eq!(try_with(&access, "wrong").await, Err(Refused::Wrong));
        }
        with_password(&access.home);
        try_with(&access, PASSWORD).await.unwrap();
    }

    #[test]
    fn a_password_does_not_show_and_has_a_salt_of_its_own() {
        let password = Password::new(PASSWORD).unwrap();
        assert_eq!(format!("{password:?}"), "Password(…)");
        assert!(password != Password::new(PASSWORD).unwrap());
        assert!(!serde_json::to_string(&password).unwrap().contains(PASSWORD));
        assert!(!Password::can_be("elevenchars") && Password::can_be("twelve chars"));
        assert!(Password::can_be(&"é".repeat(200)) && !Password::can_be(&"é".repeat(201)));
    }
}
