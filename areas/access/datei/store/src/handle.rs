//! [`ReadHandle`]: the read model as `datei-web` sees it. The renderer reads while it renders, so it
//! holds a borrowed connection, but only `datei-store`'s functions can read through it: the
//! connection is private, and every read the renderer makes is a function here over [`Reads`].

use rusqlite::Connection;

/// A borrowed connection of the read model, for `datei-web`, which names no database crate
/// (ADR-0009). Made by the host from a connection it checked out, and handed to the renderer.
#[derive(Clone, Copy)]
pub struct ReadHandle<'c> {
    conn: &'c Connection,
}

impl<'c> ReadHandle<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }
}

/// What a read of `datei-store` reads through: a [`ReadHandle`], or, for the Rebuild and the host,
/// a connection. Sealed: only `datei-store` reaches the connection behind it.
pub trait Reads: sealed::Conn {}

impl Reads for Connection {}
impl Reads for ReadHandle<'_> {}

pub(crate) mod sealed {
    use rusqlite::Connection;

    pub trait Conn {
        fn conn(&self) -> &Connection;
    }

    impl Conn for Connection {
        fn conn(&self) -> &Connection {
            self
        }
    }

    impl Conn for super::ReadHandle<'_> {
        fn conn(&self) -> &Connection {
            self.conn
        }
    }
}

/// The connection behind `reads`, for a read of this crate.
pub(crate) fn conn<R: Reads>(reads: &R) -> &Connection {
    sealed::Conn::conn(reads)
}
