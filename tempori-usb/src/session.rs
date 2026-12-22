//! Client sessions of a block server, tagged with the generation of the disk.
//!
//! A session stays bound to the disk that was present when the client opened it. After an unplug
//! the server refuses its requests, also when another disk took the place of the first one.

/// One client and the disk generation that it opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Session<S> {
    /// Client process.
    pub client: u64,
    /// Generation of the disk at the time of the open.
    pub generation: u32,
    /// Server data of the session.
    pub state: S,
}

/// Up to `N` sessions, at most one per client.
pub struct Sessions<S, const N: usize> {
    slots: [Option<Session<S>>; N],
}

impl<S, const N: usize> Sessions<S, N> {
    /// Creates an empty table.
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; N],
        }
    }

    /// Opens a session for `client` and returns its slot.
    ///
    /// A client that opens again keeps its slot, and its old state comes back. `Err` returns
    /// `state` when the table is full.
    pub fn open(
        &mut self,
        client: u64,
        generation: u32,
        state: S,
    ) -> Result<(usize, Option<S>), S> {
        let slot = self
            .slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.client == client))
            .or_else(|| self.slots.iter().position(Option::is_none));
        let Some(slot) = slot else {
            return Err(state);
        };
        let old = self.slots[slot].replace(Session {
            client,
            generation,
            state,
        });
        Ok((slot, old.map(|s| s.state)))
    }

    /// Session in `slot`.
    pub fn get_mut(&mut self, slot: usize) -> Option<&mut Session<S>> {
        self.slots.get_mut(slot)?.as_mut()
    }

    /// Ends the session in `slot` and returns its state.
    pub fn close(&mut self, slot: usize) -> Option<S> {
        self.slots.get_mut(slot)?.take().map(|s| s.state)
    }
}

impl<S, const N: usize> Default for Sessions<S, N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod test {
    use super::Sessions;

    #[test]
    fn session_keeps_the_generation_of_its_open() {
        let mut table: Sessions<&str, 2> = Sessions::new();

        let (slot, old) = table.open(17, 3, "page").unwrap();

        assert_eq!(old, None);
        let session = table.get_mut(slot).unwrap();
        assert_eq!(
            (session.client, session.generation, session.state),
            (17, 3, "page")
        );
    }

    #[test]
    fn second_open_of_a_client_replaces_its_session() {
        let mut table: Sessions<&str, 2> = Sessions::new();
        let (first, _) = table.open(17, 1, "old").unwrap();

        let (second, old) = table.open(17, 2, "new").unwrap();

        assert_eq!((second, old), (first, Some("old")));
        assert_eq!(table.get_mut(first).unwrap().generation, 2);
    }

    #[test]
    fn full_table_returns_the_state() {
        let mut table: Sessions<u8, 1> = Sessions::new();
        table.open(17, 1, 5).unwrap();

        assert_eq!(table.open(18, 1, 6), Err(6));
        assert_eq!(table.open(17, 2, 7), Ok((0, Some(5))));
    }

    #[test]
    fn closed_slot_is_free_again() {
        let mut table: Sessions<u8, 1> = Sessions::new();
        let (slot, _) = table.open(17, 1, 5).unwrap();

        assert_eq!(table.close(slot), Some(5));
        assert_eq!(table.close(slot), None);
        assert!(table.get_mut(slot).is_none());
        assert_eq!(table.open(18, 1, 6), Ok((slot, None)));
        assert!(table.get_mut(9).is_none());
    }
}
