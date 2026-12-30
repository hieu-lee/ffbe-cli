//! A game for tests: it answers requests of the CLI and notes them.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

pub type Asked = Rc<RefCell<Vec<String>>>;

struct Fake { answer: Box<dyn Fn(&str) -> String>, asked: Asked }

impl Host for Fake {
    fn agent(&self, cmd: &str) -> String {
        self.asked.borrow_mut().push(cmd.into());
        (self.answer)(cmd)
    }
    fn steps(&self, steps: Vec<Step>) -> String {
        let all: Vec<String> = steps.into_iter().map(|s| if let Step::Agent(c) = s { c } else { format!("{s:?}") }).collect();
        self.agent(&all.join(";"))
    }
    fn connect(&self) {}
    fn start(&self) {}
    fn wake(&self) -> bool {
        true
    }
    fn hung(&self) -> bool {
        false
    }
    fn pull(&self, _: &str, _: &str) -> Result<String, String> {
        Ok(String::new())
    }
}

/// A session with a game that answers like this, and the requests that it gets. `screen` is open.
pub fn game(screen: &str, answer: impl Fn(&str) -> String + 'static) -> (Session, Asked) {
    // Not the files of the player: a folder beside this program, in `target`.
    std::env::set_var("FFBE_CACHE", std::env::current_exe().unwrap().with_file_name("ffbe-test-cache"));
    let asked = Asked::default();
    let dev = Box::new(Fake { answer: Box::new(answer), asked: asked.clone() });
    (Session { dev, printed: Vec::new(), screen: screen.into(), live: !screen.is_empty(), queue: Vec::new(), coords: false, ran: false, waiting: None }, asked)
}

/// The same with one answer after the other.
pub fn script(screen: &str, replies: &[&'static str]) -> (Session, Asked) {
    let replies = RefCell::new(replies.to_vec());
    game(screen, move |cmd| {
        assert!(!replies.borrow().is_empty(), "no reply for {cmd}");
        replies.borrow_mut().remove(0).into()
    })
}
