//! The distinct prefixes of a group of chunks.
//!
//! The model is causal: what it computes at a position depends only on the
//! characters up to there. Candidates of one reading begin alike, so each
//! distinct prefix is one row, computed once and used by every chunk that
//! begins with it. This is exact, not an approximation.
use super::transformer::Chunk;

/// One row per distinct prefix, every prefix after the one it extends.
pub struct Trie {
    /// The last token of the prefix: the one the model is given at this row.
    pub tokens: Vec<u32>,
    /// The row of the prefix without its last token; the first row of a prefix
    /// of one token is its own parent.
    pub parents: Vec<u32>,
    /// Tokens before the last one: the position the model is given.
    pub depths: Vec<u32>,
    /// Rows but those of one token, by parent.
    children: Vec<u32>,
    /// For each chunk, the row of its longest prefix, which predicts the end.
    pub last: Vec<u32>,
}

/// Rows the two chunks have in common.
pub fn shared(a: &Chunk, b: &Chunk) -> usize {
    a.ids[..a.rows()]
        .iter()
        .zip(&b.ids[..b.rows()])
        .take_while(|(x, y)| x == y)
        .count()
}

impl Trie {
    /// From chunks in order of their tokens, so that equal prefixes are
    /// neighbours.
    pub fn new(chunks: &[&Chunk]) -> Self {
        let mut found = Trie {
            tokens: Vec::new(),
            parents: Vec::new(),
            depths: Vec::new(),
            children: Vec::new(),
            last: Vec::with_capacity(chunks.len()),
        };
        // Rows of the prefixes of the chunk before.
        let mut path: Vec<u32> = Vec::new();
        for (i, chunk) in chunks.iter().enumerate() {
            let common = if i == 0 {
                0
            } else {
                shared(chunks[i - 1], chunk)
            };
            path.truncate(common);
            for (depth, &token) in chunk.ids[..chunk.rows()].iter().enumerate().skip(common) {
                let row = found.tokens.len() as u32;
                found.tokens.push(token);
                found.parents.push(path.last().copied().unwrap_or(row));
                found.depths.push(depth as u32);
                path.push(row);
            }
            found.last.push(path[path.len() - 1]);
        }
        found.children = (0..found.tokens.len() as u32)
            .filter(|&row| found.depths[row as usize] > 0)
            .collect();
        found
            .children
            .sort_by_key(|&row| found.parents[row as usize]);
        found
    }

    pub fn rows(&self) -> usize {
        self.tokens.len()
    }

    /// The rows one token longer than `row`: what it has to predict.
    pub fn children(&self, row: usize) -> impl Iterator<Item = usize> + '_ {
        let first = self
            .children
            .partition_point(|&c| (self.parents[c as usize] as usize) < row);
        self.children[first..]
            .iter()
            .map(|&c| c as usize)
            .take_while(move |&c| self.parents[c] as usize == row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(ids: &[u32]) -> Chunk {
        Chunk {
            owner: 0,
            ids: ids.to_vec(),
        }
    }

    #[test]
    fn every_distinct_prefix_is_one_row() {
        let chunks = [
            chunk(&[1, 2]),
            chunk(&[1, 5, 6, 2]),
            chunk(&[1, 5, 6, 2]),
            chunk(&[1, 5, 7, 8, 2]),
            chunk(&[1, 9, 2]),
        ];
        let chunks: Vec<&Chunk> = chunks.iter().collect();
        let trie = Trie::new(&chunks);
        assert_eq!(trie.tokens, [1, 5, 6, 7, 8, 9]);
        assert_eq!(trie.parents, [0, 0, 1, 1, 3, 0]);
        assert_eq!(trie.depths, [0, 1, 2, 2, 3, 1]);
        assert_eq!(trie.children, [1, 5, 2, 3, 4]);
        assert_eq!(trie.last, [0, 2, 2, 4, 5]);
        assert_eq!(trie.children(1).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(trie.children(5).count(), 0);
        // A row is after the row it extends.
        for (row, &parent) in trie.parents.iter().enumerate().skip(1) {
            assert!((parent as usize) < row);
        }
    }
}
