//! When a spoken conversation that a wake word started is over (C231): what a person says to end it, the mark a model
//! ends its reply with when it judges the person is done, how long it listens for more after an answer, and what a
//! speech model writes down when nobody spoke.

use std::time::Duration;

/// What a model writes at the very end of its reply when it judges the conversation is over (asked for in the
/// request): taken out of what is shown and read.
pub const END_MARK: &str = "[[end]]";

/// What the request says when the conversation is spoken, so that answers suit being read aloud; with `model_ends`,
/// it also asks for `END_MARK`.
pub fn spoken_note(model_ends: bool) -> String {
    let mut note = String::from(
        "This conversation is spoken: your replies are read aloud. Reply briefly and plainly, in a few sentences, \
         without tables, code, links or lists.",
    );
    if model_ends {
        note.push_str(&format!(
            " When the person makes clear they need nothing more (they thank you, say goodbye or say they are done), \
             reply with one short closing sentence and end your reply with {END_MARK}. Never write {END_MARK} \
             otherwise."
        ));
    }
    note
}

/// `text` without the end mark, and whether it had it. While the reply is still written (`whole` false), the start
/// of a mark at its end (`[[en`) is held back too, so that it is never shown or read.
pub fn without_end_mark(text: &str, whole: bool) -> (String, bool) {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut marked = false;
    let mut at = 0;
    while let Some(found) = lower[at..].find(END_MARK) {
        out.push_str(&text[at..at + found]);
        at += found + END_MARK.len();
        marked = true;
    }
    let mut rest = &text[at..];
    if !whole {
        for n in (1..END_MARK.len()).rev() {
            let lower_rest = rest.to_ascii_lowercase();
            if lower_rest.ends_with(&END_MARK[..n]) {
                rest = &rest[..rest.len() - n];
                break;
            }
        }
    }
    out.push_str(rest);
    if marked {
        let trimmed = out.trim_end().len();
        out.truncate(trimmed);
    }
    (out, marked)
}

/// How long it listens for more after `answer` (the person need not say the wake word): `base`, twice that when the
/// answer ends with a question.
pub fn follow_up(answer: &str, base: Duration) -> Duration {
    let (shown, _) = without_end_mark(answer, true);
    if shown.trim_end().ends_with('?') {
        base * 2
    } else {
        base
    }
}

/// Words that only acknowledge, which end a conversation when they are all that was said ("Okay.", "Great, thanks").
const ACKNOWLEDGE: [&str; 17] = [
    "ok",
    "okay",
    "great",
    "cool",
    "perfect",
    "alright",
    "right",
    "fine",
    "good",
    "awesome",
    "nice",
    "no",
    "nope",
    "oh",
    "well",
    "excellent",
    "got",
];

/// What ends a conversation when it is all that was said (after acknowledging words, and before the wake word).
const CLOSINGS: [&str; 29] = [
    "thanks",
    "thank you",
    "thanks a lot",
    "thank you very much",
    "thank you so much",
    "thanks so much",
    "that's all",
    "that is all",
    "that's it",
    "that will be all",
    "that'll be all",
    "goodbye",
    "good bye",
    "bye",
    "bye bye",
    "stop",
    "never mind",
    "nevermind",
    "nothing",
    "nothing else",
    "i'm done",
    "i am done",
    "we're done",
    "done",
    "cancel",
    "see you",
    "see you later",
    "good night",
    "that's enough",
];

/// The words that ended the conversation, when `text` says the person is done ("thanks", "that's all", "goodbye",
/// or only "okay" after an answer); `None` when it asks something more. Only a short utterance: "thanks, and what
/// about tomatoes?" goes on. `wake_word` may close it ("Thank you, Sebastian").
pub fn closing(text: &str, wake_word: &str) -> Option<String> {
    let name = super::wake_word::words_of(wake_word);
    let mut words = super::wake_word::words_of(text);
    if words.is_empty() || words.len() > 7 {
        return None;
    }
    // the wake word, and "so much"/"very much" after thanks, do not change what it says
    if !name.is_empty() && words.ends_with(&name) {
        words.truncate(words.len() - name.len());
    }
    let lead = words
        .iter()
        .take_while(|w| ACKNOWLEDGE.contains(&w.as_str()))
        .count();
    let core = words[lead..].join(" ");
    let said = || text.trim().trim_end_matches(['.', '!']).to_string();
    if core.is_empty() {
        // "Okay." "Great." "No."
        return (lead > 0).then(said);
    }
    // "it" is only "got it"
    if core == "it" {
        return (words.get(lead.wrapping_sub(1)).map(String::as_str) == Some("got")).then(said);
    }
    CLOSINGS.contains(&core.as_str()).then(said)
}

/// What a speech model writes down from noise or silence (whisper's known inventions): not something the person
/// said, so it is not sent, and the conversation goes on listening.
pub fn made_up(text: &str) -> bool {
    let words = super::wake_word::words_of(text).join(" ");
    words.is_empty()
        || [
            "you",
            "thanks for watching",
            "thank you for watching",
            "thanks for watching bye",
            "please subscribe",
            "subtitles by the amara org community",
            "music",
            "applause",
        ]
        .contains(&words.as_str())
}

/// Why a conversation ended, said when it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The person said so ("that's all").
    Said(String),
    /// Nothing more was said in time.
    Quiet,
    /// The model judged the person was done.
    Model,
    /// Done, Back to chat or Esc.
    Person,
    /// The model or the engine failed.
    Failed(String),
    /// The wake word was heard by mistake (what was said did not begin with it).
    NotMeant,
}

impl Ended {
    /// The few words after "Conversation ended".
    pub fn words(&self) -> String {
        match self {
            Ended::Said(what) => format!("you said “{what}”"),
            Ended::Quiet => "nothing more was said".into(),
            Ended::Model => "the model closed it".into(),
            Ended::Person => "you ended it".into(),
            Ended::Failed(why) => why.clone(),
            Ended::NotMeant => "it was not for QuickAI".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p3_i78_short_closing_words_end_it_and_a_question_does_not() {
        let w = "Sebastian";
        for done in [
            "Thanks.",
            "Thank you, Sebastian.",
            "OK, thanks!",
            "That's all.",
            "No, that's it",
            "Goodbye",
            "Okay.",
            "Great",
            "Got it.",
            "Never mind",
            "no",
        ] {
            assert!(closing(done, w).is_some(), "{done}");
        }
        for more in [
            "Thanks, and what about tomatoes?",
            "What is the time?",
            "Okay, set a timer for ten minutes",
            "It is raining",
            "Stop the music in the kitchen please now",
        ] {
            assert_eq!(closing(more, w), None, "{more}");
        }
        assert_eq!(closing("That's all.", w).as_deref(), Some("That's all"));
    }

    #[test]
    fn the_end_mark_is_never_shown_and_says_the_model_closed_it() {
        assert_eq!(
            without_end_mark("You're welcome. Goodbye! [[end]]", true),
            ("You're welcome. Goodbye!".to_string(), true)
        );
        assert_eq!(
            without_end_mark("Goodbye [[END]]", true),
            ("Goodbye".to_string(), true)
        );
        // while it is written, the start of a mark is held back
        assert_eq!(
            without_end_mark("Goodbye! [[en", false),
            ("Goodbye! ".to_string(), false)
        );
        assert_eq!(
            without_end_mark("An array a[i] [", false),
            ("An array a[i] ".to_string(), false)
        );
        assert_eq!(
            without_end_mark("An array a[i]", true),
            ("An array a[i]".to_string(), false)
        );
        assert!(spoken_note(true).contains(END_MARK));
        assert!(!spoken_note(false).contains(END_MARK));
    }

    #[test]
    fn it_listens_longer_after_a_question_and_ignores_what_noise_makes() {
        let base = Duration::from_secs(8);
        assert_eq!(follow_up("It is ten o'clock.", base), base);
        assert_eq!(follow_up("Shall I set a timer?", base), base * 2);
        assert!(made_up("Thanks for watching!"));
        assert!(made_up(" . "));
        assert!(!made_up("What is the time?"));
        assert_eq!(Ended::Said("thanks".into()).words(), "you said “thanks”");
    }
}
