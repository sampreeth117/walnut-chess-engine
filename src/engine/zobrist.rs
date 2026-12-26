use std::sync::OnceLock;

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

pub struct ZobristKeys {
    pub pieces: [[u64; 64]; 12],
    pub castle: [u64; 16],
    pub ep_file: [u64; 8],
    pub side: u64,
}

static KEYS: OnceLock<ZobristKeys> = OnceLock::new();

#[inline]
pub fn keys() -> &'static ZobristKeys {
    KEYS.get_or_init(|| {
        let mut rng = SplitMix64::new(0x5761_6c6e_7574_4368); // "WalnutCh"
        let mut pieces = [[0u64; 64]; 12];
        for p in 0..12 {
            for sq in 0..64 {
                pieces[p][sq] = rng.next();
            }
        }
        let mut castle = [0u64; 16];
        for c in 1..16 {
            castle[c] = rng.next();
        }
        let mut ep_file = [0u64; 8];
        for f in 0..8 {
            ep_file[f] = rng.next();
        }
        let side = rng.next();
        ZobristKeys {
            pieces,
            castle,
            ep_file,
            side,
        }
    })
}
