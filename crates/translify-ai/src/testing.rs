//! A fake [`Chat`] for tests: it answers with a function and records every request, so that
//! no test reaches the network.

use std::cell::RefCell;
use std::fmt;

use crate::Error;
use crate::chat::{Chat, ChatRequest, ChatResponse};

/// The answering function of a [`FakeChat`].
type Responder<'a> = Box<dyn Fn(&ChatRequest) -> Result<String, Error> + 'a>;

/// A [`Chat`] that answers with a function instead of a model.
pub struct FakeChat<'a> {
    respond: Responder<'a>,
    requests: RefCell<Vec<ChatRequest>>,
}

impl<'a> FakeChat<'a> {
    /// A fake whose answer to each request is the text `respond` returns.
    pub fn new(respond: impl Fn(&ChatRequest) -> Result<String, Error> + 'a) -> Self {
        Self { respond: Box::new(respond), requests: RefCell::new(Vec::new()) }
    }

    /// Every request received so far.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.requests.borrow().clone()
    }
}

impl Chat for FakeChat<'_> {
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error> {
        self.requests.borrow_mut().push(request.clone());
        (self.respond)(request).map(|content| ChatResponse { content, usage: None })
    }
}

impl fmt::Debug for FakeChat<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("FakeChat").field("requests", &self.requests.borrow().len()).finish_non_exhaustive()
    }
}
