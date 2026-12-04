//! A build's cancellation check, asked between units of work inside a step.

use super::IrError;

/// How many rows of a cheap loop run between two checks.
pub const ROWS_PER_CHECK: usize = 4096;

/// Asked between units of a step's work; `true` stops the step with [`IrError::BuildCancelled`].
#[derive(Clone, Copy, Default)]
pub struct Cancel<'a>(Option<&'a (dyn Fn() -> bool + 'a)>);

impl<'a> Cancel<'a> {
    /// A check that never cancels, for callers that run a step to its end.
    pub const NEVER: Cancel<'static> = Cancel(None);

    pub fn new(cancelled: Option<&'a (dyn Fn() -> bool + 'a)>) -> Self {
        Cancel(cancelled)
    }

    /// Stops the step when cancelled.
    pub fn check(&self) -> Result<(), IrError> {
        match self.0 {
            Some(cancelled) if cancelled() => Err(IrError::BuildCancelled),
            _ => Ok(()),
        }
    }

    /// [`Self::check`] at the `n`th row of a loop whose rows each cost little, once every
    /// [`ROWS_PER_CHECK`] rows, starting with the first.
    pub fn check_row(&self, n: usize) -> Result<(), IrError> {
        if n.is_multiple_of(ROWS_PER_CHECK) {
            self.check()
        } else {
            Ok(())
        }
    }
}
