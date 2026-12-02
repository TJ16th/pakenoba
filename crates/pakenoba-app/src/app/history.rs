//! 元に戻す、やり直す。
//!
//! 変える前の状態を積んでおき、戻すときに取り出す。確認のダイアログを出す代わりに、戻せるようにする。

/// 覚えておく数の上限。
const LIMIT: usize = 200;

pub(super) struct History<T> {
    past: Vec<Step<T>>,
    future: Vec<Step<T>>,
    /// いちばん新しい記録が、このフレームで積まれたものか（名前を付ける間）。
    fresh: bool,
    /// 上限を超えて、古い記録を捨てたか（履歴の欄の最初の行の名前を変える）。
    pub trimmed: bool,
}

/// 1 つの記録: 変える前の状態と、そのあとの操作の名前（履歴の欄に出す）。
struct Step<T> {
    state: T,
    label: Option<String>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        History { past: Vec::new(), future: Vec::new(), fresh: false, trimmed: false }
    }
}

impl<T> History<T> {
    /// 変える前の状態を覚える。新しく変えたら、やり直しの先は捨てる。
    pub fn record(&mut self, before: T) {
        self.past.push(Step { state: before, label: None });
        if self.past.len() > LIMIT {
            self.past.remove(0);
            self.trimmed = true;
        }
        self.future.clear();
        self.fresh = true;
    }

    /// いま積んだ記録に、操作の名前を付ける（まだ名前がなければ）。同じフレームの中でだけ。
    pub fn label(&mut self, label: impl Into<String>) {
        if self.fresh
            && let Some(last) = self.past.last_mut()
            && last.label.is_none()
        {
            last.label = Some(label.into());
        }
    }

    /// このフレームで記録を積んだか。
    pub fn fresh(&self) -> bool {
        self.fresh && !self.past.is_empty()
    }

    /// フレームの終わり: このフレームで積んだ記録の名前を、前後の違いから付け直す（`describe` は、変える前の状態から名前を作る）。
    /// 違いから分からなければ（None）、コマンドで付けた名前のまま。
    pub fn settle(&mut self, describe: impl FnOnce(&T) -> Option<String>) {
        if std::mem::take(&mut self.fresh)
            && let Some(last) = self.past.last_mut()
            && let Some(label) = describe(&last.state)
        {
            last.label = Some(label);
        }
    }

    /// 1 つ前の状態を返す。いまの状態（`current` で作る）は、やり直し用に取っておく。
    pub fn undo(&mut self, current: impl FnOnce() -> T) -> Option<T> {
        let before = self.past.pop()?;
        self.future.push(Step { state: current(), label: before.label });
        self.fresh = false;
        Some(before.state)
    }

    /// 戻したものを、やり直す。
    pub fn redo(&mut self, current: impl FnOnce() -> T) -> Option<T> {
        let after = self.future.pop()?;
        self.past.push(Step { state: current(), label: after.label });
        self.fresh = false;
        Some(after.state)
    }

    /// 元に戻せる数（エージェントの依頼のあとに、ほかの変更がないかを見るため。履歴の欄では、いまの位置）。
    pub fn depth(&self) -> usize {
        self.past.len()
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// 操作の名前を、古い順に（元に戻せるもの、やり直せるものの順）。
    pub fn labels(&self) -> Vec<Option<&str>> {
        self.past.iter().chain(self.future.iter().rev()).map(|s| s.label.as_deref()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 戻して_やり直せる() {
        let mut history = History::default();
        let mut state = 0;
        for next in 1..=3 {
            history.record(state);
            state = next;
        }
        assert!(history.can_undo() && !history.can_redo());
        state = history.undo(|| state).unwrap();
        assert_eq!(state, 2);
        state = history.undo(|| state).unwrap();
        assert_eq!(state, 1);
        assert!(history.can_redo());
        state = history.redo(|| state).unwrap();
        assert_eq!(state, 2);
        state = history.redo(|| state).unwrap();
        assert_eq!(state, 3);
        assert!(history.redo(|| state).is_none());
    }

    #[test]
    fn 戻したあとに変えたら_やり直しの先は捨てる() {
        let mut history = History::default();
        history.record(0);
        history.record(1);
        let state = history.undo(|| 2).unwrap();
        assert_eq!(state, 1);
        history.record(state);
        assert!(!history.can_redo());
        // 戻せないときは、いまの状態を作らない（やり直しにも積まない）。
        let mut empty: History<i32> = History::default();
        assert!(empty.undo(|| panic!("呼ばれない")).is_none());
        assert!(!empty.can_redo());
    }

    #[test]
    fn 覚える数には上限がある() {
        let mut history = History::default();
        for i in 0..LIMIT + 50 {
            history.record(i);
        }
        let mut count = 0;
        let mut last = 0;
        while let Some(state) = history.undo(|| 0) {
            last = state;
            count += 1;
        }
        assert_eq!(count, LIMIT);
        assert_eq!(last, 50, "古いものから捨てる");
        assert!(history.trimmed);
    }

    #[test]
    fn 操作の名前は_戻してもやり直しても操作に付いていく() {
        let mut history = History::default();
        history.record(0);
        history.label("足した");
        history.label("上書きしない");
        history.settle(|_| None);
        history.record(1);
        history.settle(|before| Some(format!("{before} から変えた")));
        // フレームが変わったあとの名前は付けない。
        history.label("あとから");
        assert_eq!(history.labels(), [Some("足した"), Some("1 から変えた")]);
        let state = history.undo(|| 2).unwrap();
        assert_eq!(state, 1);
        assert_eq!(history.labels(), [Some("足した"), Some("1 から変えた")], "やり直せる側に移っても、名前と順は同じ");
        assert_eq!(history.depth(), 1);
        history.redo(|| 1);
        assert_eq!(history.labels(), [Some("足した"), Some("1 から変えた")]);
    }
}
