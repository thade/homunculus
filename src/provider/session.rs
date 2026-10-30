use crate::provider::{Caller, Wire};

pub(crate) struct Session {
    pub caller: Caller,
    pub wire: Box<dyn Wire>,
    /// Steps kept per session.
    pub session_steps: usize,
    /// Wall clock for all lookups in one request.
    pub lookup_timeout_s: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test1() {
        assert_eq!(1, 1);
        assert!(true);
    }
}
