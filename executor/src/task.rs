use std::{
    cell::{RefCell, RefMut},
    collections::VecDeque,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use blit_util::arena::{Arena, Index};

/// identifies a task within a local executor
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskId(Index<Task>);

pub type ScopeId = Index<Option<TaskId>>;

pub struct TaskExecutor {
    storage: RefCell<TaskStorage>,
    ready: Arc<ReadyQueue>,
    batch: RefCell<VecDeque<TaskId>>,
}

impl TaskExecutor {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            storage: RefCell::new(TaskStorage {
                tasks: Arena::new(),
                scopes: Arena::new(),
            }),
            ready: Arc::new(ReadyQueue {
                tasks: Mutex::new(VecDeque::new()),
                wake: Box::new(wake),
            }),
            batch: RefCell::new(VecDeque::new()),
        }
    }

    pub fn spawn(&self, scope: &mut Option<ScopeId>, future: impl Future<Output = ()> + 'static) -> TaskId {
        let mut storage = self.storage.borrow_mut();
        let scope = *scope.get_or_insert_with(|| storage.scopes.insert(None));
        let next = *storage.scopes.get(scope).unwrap();
        let id = TaskId(storage.tasks.insert_with(|id| Task {
            future: Some(Box::pin(future)),
            wake: Arc::new(TaskWake {
                id: TaskId(id),
                queued: AtomicBool::new(false),
                ready: self.ready.clone(),
            }),
            scope,
            previous: None,
            next,
        }));
        if let Some(next) = next {
            storage.tasks.get_mut(next.0).unwrap().previous = Some(id);
        }
        *storage.scopes.get_mut(scope).unwrap() = Some(id);
        let wake = storage.tasks.get(id.0).unwrap().wake.clone();
        drop(storage);
        wake.notify();
        id
    }

    pub fn run_ready(&self, mut polled: impl FnMut(TaskId)) -> bool {
        struct ReadyBatch<'a> {
            executor: &'a TaskExecutor,
            tasks: RefMut<'a, VecDeque<TaskId>>,
            current: Option<TaskId>,
        }

        impl Drop for ReadyBatch<'_> {
            fn drop(&mut self) {
                if let Some(id) = self.current {
                    self.executor.remove(id);
                }
                if !self.tasks.is_empty() {
                    (self.executor.ready.wake)();
                }
            }
        }

        let mut batch = ReadyBatch {
            executor: self,
            tasks: self.batch.borrow_mut(),
            current: None,
        };
        {
            let mut ready = self.ready.tasks.lock().unwrap();
            // wakes during polling remain queued for the next run
            if batch.tasks.is_empty() {
                std::mem::swap(&mut *batch.tasks, &mut ready);
            } else {
                batch.tasks.append(&mut ready);
            }
        }
        let mut ran = false;
        while let Some(id) = batch.tasks.pop_front() {
            let Some((mut future, wake)) = ({
                let mut storage = self.storage.borrow_mut();
                storage
                    .tasks
                    .get_mut(id.0)
                    .map(|task| (task.future.take().expect("task already running"), task.wake.clone()))
            }) else {
                continue;
            };
            batch.current = Some(id);
            wake.queued.swap(false, Ordering::Acquire);
            let waker = Waker::from(wake);
            let mut context = Context::from_waker(&waker);
            match future.as_mut().poll(&mut context) {
                Poll::Ready(()) => {
                    self.remove(id);
                }
                Poll::Pending => {
                    let mut storage = self.storage.borrow_mut();
                    if let Some(task) = storage.tasks.get_mut(id.0) {
                        task.future = Some(future);
                    }
                }
            }
            batch.current = None;
            ran = true;
            polled(id);
        }
        ran
    }

    pub fn cancel(&self, id: TaskId, scope: ScopeId) -> bool {
        let owned = self
            .storage
            .borrow()
            .tasks
            .get(id.0)
            .is_some_and(|task| task.scope == scope);
        owned && self.remove(id)
    }

    pub fn clear(&self, scope: ScopeId) {
        loop {
            let head = self.storage.borrow().scopes.get(scope).copied().flatten();
            let Some(task) = head else {
                break;
            };
            self.remove(task);
        }
        self.storage.borrow_mut().scopes.remove(scope);
    }

    pub fn remove(&self, id: TaskId) -> bool {
        let mut storage = self.storage.borrow_mut();
        let Some(task) = storage.tasks.remove(id.0) else {
            return false;
        };
        if let Some(previous) = task.previous {
            storage.tasks.get_mut(previous.0).unwrap().next = task.next;
        } else if let Some(head) = storage.scopes.get_mut(task.scope) {
            *head = task.next;
        }
        if let Some(next) = task.next {
            storage.tasks.get_mut(next.0).unwrap().previous = task.previous;
        }
        // dropping the future may cancel other tasks
        drop(storage);
        drop(task);
        true
    }
}

struct TaskStorage {
    tasks: Arena<Task>,
    scopes: Arena<Option<TaskId>>,
}

struct Task {
    future: Option<Pin<Box<dyn Future<Output = ()>>>>,
    wake: Arc<TaskWake>,
    scope: ScopeId,
    previous: Option<TaskId>,
    next: Option<TaskId>,
}

struct TaskWake {
    id: TaskId,
    queued: AtomicBool,
    ready: Arc<ReadyQueue>,
}

struct ReadyQueue {
    tasks: Mutex<VecDeque<TaskId>>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Wake for TaskWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.notify();
    }
}

impl TaskWake {
    fn notify(&self) {
        if self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let wake = {
            let mut tasks = self.ready.tasks.lock().unwrap();
            let wake = tasks.is_empty();
            tasks.push_back(self.id);
            wake
        };
        if wake {
            (self.ready.wake)();
        }
    }
}

#[cfg(test)]
mod test {
    use std::{
        future::{pending, poll_fn},
        panic::{AssertUnwindSafe, catch_unwind},
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        task::Poll,
    };

    use super::*;

    #[test]
    fn ready_queue_skips_canceled_tasks_and_coalesces_wakes() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let executor = TaskExecutor::new({
            let wakes = wakes.clone();
            move || {
                wakes.fetch_add(1, Ordering::Relaxed);
            }
        });
        let mut scope = None;
        let canceled = executor.spawn(&mut scope, pending::<()>());
        executor.cancel(canceled, scope.unwrap());
        let polls = Arc::new(AtomicUsize::new(0));
        let stored = Arc::new(Mutex::new(None));
        let task = executor.spawn(
            &mut scope,
            poll_fn({
                let polls = polls.clone();
                let stored = stored.clone();
                move |context| {
                    if polls.fetch_add(1, Ordering::Relaxed) == 1 {
                        context.waker().wake_by_ref();
                    }
                    *stored.lock().unwrap() = Some(context.waker().clone());
                    Poll::Pending
                }
            }),
        );

        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert!(executor.run_ready(|_| {}));
        assert_eq!(polls.load(Ordering::Relaxed), 1);
        let waker = stored.lock().unwrap().take().unwrap();
        waker.wake_by_ref();
        waker.wake_by_ref();
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        assert!(executor.run_ready(|_| {}));
        assert_eq!(polls.load(Ordering::Relaxed), 2);
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
        assert!(executor.run_ready(|_| {}));
        assert_eq!(polls.load(Ordering::Relaxed), 3);
        executor.cancel(task, scope.unwrap());
        let replacement = executor.spawn(&mut scope, pending::<()>());
        assert_ne!(replacement, task);
        assert!(executor.run_ready(|id| assert_eq!(id, replacement)));
        waker.wake_by_ref();
        assert!(!executor.run_ready(|_| panic!("canceled task woke replacement")));
        executor.cancel(replacement, scope.unwrap());
    }

    #[test]
    fn panicking_tasks_are_removed_and_remaining_tasks_still_run() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let executor = TaskExecutor::new({
            let wakes = wakes.clone();
            move || {
                wakes.fetch_add(1, Ordering::Relaxed);
            }
        });
        let mut scope = None;
        let panicking = executor.spawn(&mut scope, async { panic!("task panicked") });
        let remaining = executor.spawn(&mut scope, pending::<()>());
        let last = executor.spawn(&mut scope, pending::<()>());

        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert!(catch_unwind(AssertUnwindSafe(|| executor.run_ready(|_| {}))).is_err());
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        assert!(!executor.cancel(panicking, scope.unwrap()));
        assert!(
            catch_unwind(AssertUnwindSafe(|| executor.run_ready(|id| {
                assert_eq!(id, remaining);
                panic!("post poll check failed");
            })))
            .is_err()
        );
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
        assert!(executor.run_ready(|id| assert_eq!(id, last)));
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
        executor.cancel(remaining, scope.unwrap());
        executor.cancel(last, scope.unwrap());
    }
}
