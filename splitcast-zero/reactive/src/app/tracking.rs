//! Only a declaration evaluation installs a listener. Native effects run
//! outside that scope. Dropping the last cache entry removes its edges.
use super::*;
use std::rc::Weak;

pub(super) type Queue = Rc<RefCell<BTreeSet<Key>>>;
type Subscribers = RefCell<BTreeMap<usize, Weak<Observer>>>;
struct Signal<T> {
    value: RefCell<T>,
    readers: Rc<Subscribers>,
}

/// Reads in root and component renders subscribe automatically. Outside
/// rendering, get() is a snapshot and does not keep an application alive.
pub struct State<T>(Rc<Signal<T>>);
impl<T> PartialEq for State<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl<T> Eq for State<T> {}
impl<T> Clone for State<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T: Clone + Eq + 'static> State<T> {
    pub fn new(value: T) -> Self {
        Self(Rc::new(Signal {
            value: RefCell::new(value),
            readers: Rc::default(),
        }))
    }
    pub fn get(&self) -> T {
        ACTIVE.with_borrow(|active| {
            if let Some(observer) = active {
                let id = Rc::as_ptr(observer) as usize;
                self.0.readers.borrow_mut().entry(id).or_insert_with(|| {
                    observer
                        .sources
                        .borrow_mut()
                        .push(Rc::downgrade(&self.0.readers));
                    Rc::downgrade(observer)
                });
            }
        });
        self.0.value.borrow().clone()
    }
    pub fn set(&self, value: T) -> bool {
        let mut old = self.0.value.borrow_mut();
        if *old == value {
            return false;
        }
        *old = value;
        drop(old);
        for observer in self.0.readers.borrow().values().filter_map(Weak::upgrade) {
            observer.queue.borrow_mut().insert(observer.key.clone());
        }
        true
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<Observer>>> = const { RefCell::new(None) };
}

pub(super) struct Observer {
    key: Key,
    queue: Queue,
    sources: RefCell<Vec<Weak<Subscribers>>>,
}
impl Drop for Observer {
    fn drop(&mut self) {
        let id = std::ptr::from_ref(self) as usize;
        for readers in self.sources.get_mut().iter().filter_map(Weak::upgrade) {
            readers.borrow_mut().remove(&id);
        }
    }
}
struct Restore(Option<Rc<Observer>>);
impl Drop for Restore {
    fn drop(&mut self) {
        ACTIVE.set(self.0.take());
    }
}
pub(super) fn track<T>(
    key: &Key,
    queue: &Queue,
    render: impl FnOnce() -> Result<T>,
) -> Result<(T, Rc<Observer>)> {
    let observer = Rc::new(Observer {
        key: key.clone(),
        queue: queue.clone(),
        sources: RefCell::default(),
    });
    let _restore = Restore(ACTIVE.replace(Some(observer.clone())));
    Ok((render()?, observer))
}

// Keep notifications that arrive during evaluation. On rejection or unwind
// also restore the original work, since the old subscriptions still apply.
pub(super) struct Batch {
    queue: Queue,
    pub keys: BTreeSet<Key>,
}
impl Batch {
    pub fn begin(queue: &Queue) -> Self {
        Self {
            queue: queue.clone(),
            keys: queue.take(),
        }
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        self.queue.borrow_mut().append(&mut self.keys);
    }
}
