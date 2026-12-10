//! Whose the downloads under way are, so that no more of them finish than the link allows. A download counts
//! only when it has finished, so that a dropped one can resume; until then its recipient holds one of those
//! left.

/// How long a download that stopped part way stays its recipient's, to be gone on with.
pub const HELD_SECS: u64 = 120;

#[derive(Default)]
pub struct Claims(Vec<Claim>);

struct Claim {
    who: String,
    /// Responses to them being sent now.
    open: u32,
    /// Some of the file has gone to them, so there is something to go on with.
    got: bool,
    /// Unix seconds when one last started or ended.
    since: u64,
}

impl Claims {
    /// Whether `who` may be sent to, with `left` downloads the link still allows: they hold one already, or
    /// one is free. Each yes is answered by `let_go` or `done`.
    pub fn take(&mut self, who: &str, left: u32, now: u64) -> bool {
        self.0
            .retain(|c| c.open > 0 || now.saturating_sub(c.since) < HELD_SECS);
        if let Some(claim) = self.0.iter_mut().find(|c| c.who == who) {
            claim.open += 1;
            claim.since = now;
        } else if self.0.len() < left as usize {
            self.0.push(Claim {
                who: who.to_owned(),
                open: 1,
                got: false,
                since: now,
            });
        } else {
            return false;
        }
        true
    }

    /// A response to `who` ended without finishing their download; `got` when some of the file was in it. One
    /// that never got any holds nothing once their last response has ended.
    pub fn let_go(&mut self, who: &str, got: bool, now: u64) {
        if let Some(at) = self.0.iter().position(|c| c.who == who) {
            let claim = &mut self.0[at];
            claim.open = claim.open.saturating_sub(1);
            claim.got |= got;
            claim.since = now;
            if claim.open == 0 && !claim.got {
                self.0.remove(at);
            }
        }
    }

    /// The download of `who` finished: it is counted now, and no longer held.
    pub fn done(&mut self, who: &str) {
        self.0.retain(|c| c.who != who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_held_while_it_is_sent_and_for_a_while_after() {
        let mut claims = Claims::default();
        assert!(claims.take("a", 1, 1000));
        // However long it takes, while it is being sent.
        assert!(!claims.take("b", 1, 1000 + 10 * HELD_SECS));
        claims.let_go("a", true, 5000);
        assert!(!claims.take("b", 1, 5000 + HELD_SECS - 1));
        // Given up on: someone else's now.
        assert!(claims.take("b", 1, 5000 + HELD_SECS));
        assert!(!claims.take("a", 1, 5000 + HELD_SECS));
    }

    #[test]
    fn a_request_that_never_got_a_byte_holds_nothing() {
        let mut claims = Claims::default();
        assert!(claims.take("a", 1, 0));
        claims.let_go("a", false, 0);
        assert!(claims.take("b", 1, 0));
        // One that had some keeps it, whatever their next try gets.
        claims.let_go("b", true, 0);
        assert!(claims.take("b", 1, 0));
        claims.let_go("b", false, 0);
        assert!(!claims.take("a", 1, 0));
    }

    #[test]
    fn as_many_hold_one_as_there_are_downloads_left() {
        let mut claims = Claims::default();
        assert!(claims.take("a", 2, 0));
        assert!(claims.take("a", 2, 0), "their second request is theirs");
        assert!(claims.take("b", 2, 0));
        assert!(!claims.take("c", 2, 0));
        claims.done("a");
        // One has been counted, so one is left, and b holds it.
        assert!(!claims.take("c", 1, 0));
    }
}
