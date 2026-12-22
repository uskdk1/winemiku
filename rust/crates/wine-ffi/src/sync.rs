//! 잠금과 스레드 사이 이벤트 큐.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// 다른 스레드가 패닉으로 오염시킨 잠금도 그대로 잡는다 (FFI 진입점은 `ffi_guard` 가 패닉을 막고 계속 돈다).
pub fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Rust 스레드(zbus 등)가 넣고 Wine 스레드가 꺼내 가는 이벤트 큐. 가득 차면 오래된 것부터 버린다.
pub struct EventQueue<T> {
    items: Mutex<VecDeque<T>>,
    cvar: Condvar,
}

impl<T> Default for EventQueue<T> {
    fn default() -> Self {
        Self {
            items: Mutex::new(VecDeque::new()),
            cvar: Condvar::new(),
        }
    }
}

impl<T> EventQueue<T> {
    pub const CAPACITY: usize = 64;

    pub fn push(&self, ev: T) {
        let mut q = lock(&self.items);
        if q.len() >= Self::CAPACITY {
            q.pop_front();
        }
        q.push_back(ev);
        self.cvar.notify_one();
    }

    /// 최대 `timeout` 동안 기다린다. Wine 이 스레드를 강제 종료(forced-unwind)할 수 있으므로
    /// `ffi_guard` **바깥**에서 부른다.
    pub fn wait_pop(&self, timeout: Duration) -> Option<T> {
        let mut q = lock(&self.items);
        if let Some(ev) = q.pop_front() {
            return Some(ev);
        }
        let (mut q, _) = self.cvar.wait_timeout(q, timeout).unwrap_or_else(|e| e.into_inner());
        q.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_queue_fifo_and_bounded() {
        let q = EventQueue::default();
        for i in 0..EventQueue::<usize>::CAPACITY + 5 {
            q.push(i);
        }
        // 가장 오래된 5개는 버려지고 5부터 남아야 함
        assert_eq!(q.wait_pop(Duration::from_millis(1)), Some(5));
        assert_eq!(q.wait_pop(Duration::from_millis(1)), Some(6));
    }

    #[test]
    fn event_queue_timeout_returns_none() {
        let q = EventQueue::<u32>::default();
        assert!(q.wait_pop(Duration::from_millis(5)).is_none());
    }
}
