//! Checklists, which Premium accounts send: tasks that members tick off,
//! and maybe add to.

use tg_tl::{enums, functions, types};

use super::{Client, InputMessage, Message};
use crate::peers::PeerId;
use crate::Error;

fn text(text: &str) -> enums::TextWithEntities {
    types::TextWithEntities {
        text: text.to_owned(),
        entities: Vec::new(),
    }
    .into()
}

fn plain(text: &enums::TextWithEntities) -> String {
    let enums::TextWithEntities::TextWithEntities(text) = text;
    text.text.clone()
}

fn items(first_id: i32, tasks: &[String]) -> Vec<enums::TodoItem> {
    tasks
        .iter()
        .zip(first_id..)
        .map(|(title, id)| types::TodoItem { id, title: text(title) }.into())
        .collect()
}

/// A checklist to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewChecklist {
    pub title: String,
    pub tasks: Vec<String>,
    /// Others in the chat can add tasks.
    pub others_can_add: bool,
    /// Others in the chat can tick tasks off.
    pub others_can_complete: bool,
}

impl NewChecklist {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn task(mut self, title: impl Into<String>) -> Self {
        self.tasks.push(title.into());
        self
    }

    pub fn others_can_add(mut self) -> Self {
        self.others_can_add = true;
        self
    }

    pub fn others_can_complete(mut self) -> Self {
        self.others_can_complete = true;
        self
    }
}

impl From<NewChecklist> for enums::InputMedia {
    /// Tasks are numbered from 1, in order.
    fn from(checklist: NewChecklist) -> Self {
        types::InputMediaTodo {
            todo: types::TodoList {
                others_can_append: checklist.others_can_add,
                others_can_complete: checklist.others_can_complete,
                title: text(&checklist.title),
                list: items(1, &checklist.tasks),
            }
            .into(),
        }
        .into()
    }
}

/// One task of a checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistTask {
    pub id: i32,
    pub title: String,
    /// Who ticked it off, and when.
    pub completed: Option<(PeerId, i32)>,
}

/// A checklist in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checklist {
    pub title: String,
    pub tasks: Vec<ChecklistTask>,
    pub others_can_add: bool,
    pub others_can_complete: bool,
}

impl Checklist {
    /// `None` for media that are not a checklist.
    pub fn from_media(media: &enums::MessageMedia) -> Option<Self> {
        let enums::MessageMedia::ToDo(media) = media else {
            return None;
        };
        let enums::TodoList::TodoList(list) = &media.todo;
        let completions = media.completions.as_deref().unwrap_or_default();
        let tasks = list
            .list
            .iter()
            .map(|enums::TodoItem::TodoItem(item)| ChecklistTask {
                id: item.id,
                title: plain(&item.title),
                completed: completions
                    .iter()
                    .find_map(|enums::TodoCompletion::TodoCompletion(done)| {
                        (done.id == item.id).then(|| (PeerId::from_peer(&done.completed_by), done.date))
                    }),
            })
            .collect();
        Some(Self {
            title: plain(&list.title),
            tasks,
            others_can_add: list.others_can_append,
            others_can_complete: list.others_can_complete,
        })
    }

    /// The id that a task added next gets.
    pub fn next_task_id(&self) -> i32 {
        self.tasks.iter().map(|task| task.id).max().unwrap_or(0) + 1
    }
}

impl Message {
    /// The checklist that the message holds, if it holds one.
    pub fn checklist(&self) -> Option<Checklist> {
        Checklist::from_media(self.media()?)
    }
}

impl Client {
    /// Sends a checklist. Needs Premium.
    pub async fn send_checklist(&self, chat: PeerId, checklist: NewChecklist) -> Result<Message, Error> {
        self.send_message(chat, InputMessage::default().media(checklist)).await
    }

    /// Ticks tasks of a checklist off, and others back on.
    pub async fn complete_checklist_tasks(
        &self,
        chat: PeerId,
        message_id: i32,
        completed: &[i32],
        not_completed: &[i32],
    ) -> Result<(), Error> {
        let request = functions::messages::ToggleTodoCompleted {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            completed: completed.to_vec(),
            incompleted: not_completed.to_vec(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Adds tasks to the checklist in a message, numbered after its last.
    pub async fn add_checklist_tasks(&self, message: &Message, tasks: &[String]) -> Result<(), Error> {
        let checklist = message
            .checklist()
            .ok_or(Error::Unexpected("the message holds no checklist"))?;
        let chat = message.chat().ok_or(Error::Unexpected("the message is in no chat"))?;
        let request = functions::messages::AppendTodoList {
            peer: self.input_peer(chat).await?,
            msg_id: message.id(),
            list: items(checklist.next_task_id(), tasks),
        };
        self.invoke(&request).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_added_next_come_after_the_highest_id() {
        let task = |id| ChecklistTask {
            id,
            title: String::new(),
            completed: None,
        };
        let mut checklist = Checklist {
            title: String::new(),
            tasks: vec![task(5), task(1)],
            others_can_add: false,
            others_can_complete: false,
        };
        assert_eq!(checklist.next_task_id(), 6);
        checklist.tasks.clear();
        assert_eq!(checklist.next_task_id(), 1);
    }
}
