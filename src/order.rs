use rand::seq::SliceRandom;
pub const MODES: [&str; 4] = ["顺序播放", "列表循环", "单曲循环", "随机播放"];
#[derive(Default)]
pub struct Order {
    pub ids: Vec<i64>,
    bag: Vec<i64>,
    history: Vec<i64>,
    at: usize,
}
impl Order {
    pub fn reset(&mut self, ids: Vec<i64>) {
        *self = Self {
            ids,
            ..Self::default()
        }
    }
    pub fn clear_shuffle(&mut self) {
        self.history.clear();
        self.bag.clear();
        self.at = 0;
    }
    pub fn step(&mut self, id: i64, mode: usize, next: bool, auto: bool) -> Option<i64> {
        if auto && mode == 2 {
            return Some(id);
        }
        let n = self.ids.len();
        if n == 0 {
            return None;
        }
        if mode == 3 {
            let init = self.history.get(self.at) != Some(&id);
            if init {
                self.clear_shuffle();
                if self.ids.contains(&id) {
                    self.history.push(id)
                }
            }
            if !next {
                self.at = self.at.saturating_sub(1);
                return self.history.get(self.at).or(self.ids.first()).copied();
            }
            if self.at + 1 < self.history.len() {
                self.at += 1;
                return Some(self.history[self.at]);
            }
            if self.bag.is_empty() {
                self.bag.clone_from(&self.ids);
                if init && n > 1 {
                    self.bag.retain(|x| *x != id)
                }
                self.bag.shuffle(&mut rand::thread_rng());
                if self.bag.last() == Some(&id) {
                    self.bag.swap(0, n - 1)
                }
            }
            let pick = self.bag.pop()?;
            self.history.push(pick);
            if self.history.len() > 512 {
                self.history.remove(0);
            }
            self.at = self.history.len() - 1;
            return Some(pick);
        }
        let pos = self.ids.iter().position(|x| *x == id);
        let i = match pos {
            None if auto && mode != 1 => return None,
            None if next => 0,
            None => n - 1,
            Some(i) if next && i + 1 < n => i + 1,
            Some(_) if next && mode == 1 => 0,
            Some(_) if next => return None,
            Some(0) if mode == 1 => n - 1,
            Some(i) => i.saturating_sub(1),
        };
        Some(self.ids[i])
    }
}
