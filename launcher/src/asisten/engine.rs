//! The model on this PC: fetched once, run by llama.cpp (bin\llama) on the graphics card as far as it fits, asleep when
//! nobody asks. Which model it is depends on this very PC: the most capable one that still writes fast enough here.
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::llm::{self, Mind};
use crate::util::{hidden_command, random_token};

/// it writes at least this many tokens a second, or the next smaller one is tried
pub const FAST: f64 = 15.0;

/// nobody asked for so long (seconds): longer than the engine takes to fall asleep
const REST: u64 = 1200;
/// the same on battery: a card that is held on to takes some watts all the while
const REST_ON_BATTERY: u64 = 300;

/// a graphics card with less room than this (MB) is an old or a small one
const SMALL: u32 = 5500;

/// whose eyes are written again in 8 bits on this PC, and how many bytes they have before
const SMALLER_EYES: (&str, u64) = ("gemma4-e4b", 990_372_672);

/// What a model that hardly fits can go without to lie on the card whole with CUDA, which needs more of its memory than
/// Vulkan does: what costs the person least comes first.
const LESS_FREE: u8 = 1;
const NO_HELPER: u8 = 2;
const SHORTER: u8 = 4;
const TIGHT: [(u8, &str); 3] = [
    (LESS_FREE, "CUDA, lebih penuh"),
    (NO_HELPER, "CUDA, tanpa penebak kata"),
    (SHORTER, "CUDA, percakapan lebih pendek"),
];

/// The ways to run a mixture of experts that does not fit on the graphics card. Which one is the fastest depends on the
/// card, its slot and the PC's memory, so they are tried (`tune`); the first is taken until then.
/// Measured by others on a GTX 1070: the cache of experts made it slower, guessing words with the model's own head faster.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    id: &'static str,
    /// the busiest experts are copied to the card as they are needed
    cache: bool,
    /// what of that the processor works out instead of copying it
    share: &'static str,
    /// the model's own head guesses the next word (only where it has one)
    guess: bool,
}

const WAYS: &[Way] = &[
    Way {
        id: "tebak",
        cache: false,
        share: "",
        guess: true,
    },
    Way {
        id: "polos",
        cache: false,
        share: "",
        guess: false,
    },
    Way {
        id: "bagi",
        cache: true,
        share: "0.9",
        guess: true,
    },
    Way {
        id: "bagi-polos",
        cache: true,
        share: "0.9",
        guess: false,
    },
    Way {
        id: "cache",
        cache: true,
        share: "",
        guess: false,
    },
];

/// "Qwen4-35B-A3B": of its 35 billion numbers 3 billion work on each word
fn is_mixture(name: &str) -> bool {
    static A: std::sync::OnceLock<regex_lite::Regex> = std::sync::OnceLock::new();
    A.get_or_init(|| regex_lite::Regex::new(r"(?i)-a\d+(?:\.\d+)?b\b").unwrap())
        .is_match(name)
}

/// does it carry a head that guesses words in its own file?
fn guesses(name: &str) -> bool {
    name.to_lowercase().starts_with("qwen4-")
}

/// batch and expert-cache flags for a MoE way; `spare`: the card gave up once
fn way_cache_args(w: &Way, spare: bool) -> Vec<&'static str> {
    // each piece of a prompt takes the experts along to the card once: larger ones cost less
    let mut l = if spare {
        vec!["-b", "512", "-ub", "320"]
    } else {
        vec!["-b", "1024", "-ub", "1024"]
    };
    if w.cache {
        l.push("--moe-cache-fit");
        if !w.share.is_empty() {
            l.extend(["--moe-cache-cpu-share", w.share]);
        }
    }
    l
}

/// what the engine is told for a way; `spare`: the card gave up once
#[cfg_attr(not(test), allow(dead_code))]
fn way_args(w: &Way, spare: bool) -> Vec<&'static str> {
    let mut l = way_cache_args(w, spare);
    if w.guess {
        l.extend(["--spec-type", "draft-mtp", "--spec-draft-n-max", "1", "--spec-draft-p-min", "0.5"]);
    }
    l
}

/// Words that stood there before, a name, a line of a note, a form, are guessed from the text itself: after 24 tokens that
/// are the same as somewhere earlier up to 8 more, which the model only checks. In the trial of 31 December 2026 only 8 to
/// 35 of 100 were right with 32 at once: a card that reads slowly loses by that, so it is measured first (`from_text`).
const AGAIN: &[&str] = &[
    "--spec-ngram-mod-n-match",
    "24",
    "--spec-ngram-mod-n-min",
    "4",
    "--spec-ngram-mod-n-max",
    "8",
];
/// On a 4 GB CUDA card or a MoE model, an 8-word draft pushes verification batches too high (VRAM / expert-union cost);
/// capping at 4 keeps the batch within 5 tokens (matching the 1-warp Maxwell layout in patches/llama/maxwell.patch).
const AGAIN_TIGHT: &[&str] = &[
    "--spec-ngram-mod-n-match",
    "24",
    "--spec-ngram-mod-n-min",
    "2",
    "--spec-ngram-mod-n-max",
    "4",
];

fn draft_str(n: u8) -> &'static str {
    match n {
        2 => "2",
        3 => "3",
        4 => "4",
        _ => "1",
    }
}

/// how the engine guesses the next words; `helper`: with a small MTP drafter (external or built-in), `most` words at a time,
/// `tight_again`: cap ngram drafts on small CUDA cards and MoE models, `p_min`: skip low-confidence MoE drafts
fn spec_args(
    helper: bool,
    again: bool,
    most: &'static str,
    tight_again: bool,
    p_min: bool,
) -> Vec<&'static str> {
    let mut l = match (helper, again) {
        (true, true) => vec!["--spec-type", "ngram-mod,draft-mtp"],
        (true, false) => vec!["--spec-type", "draft-mtp"],
        (false, true) => vec!["--spec-type", "ngram-mod"],
        (false, false) => return vec![],
    };
    if again {
        l.extend(if tight_again { AGAIN_TIGHT } else { AGAIN });
    }
    if helper {
        l.extend(["--spec-draft-n-max", most]);
        if p_min {
            l.extend(["--spec-draft-p-min", "0.5"]);
        }
    }
    l
}

/// the talk in the card's memory in 8 bits instead of 16: half the room
const EIGHT: &[&str] = &["--cache-type-k", "q8_0", "--cache-type-v", "q8_0"];

/// The engine for NVIDIA's cards of 2014 to 2016 (Maxwell, sm_52), which NVIDIA's own way (CUDA) can run quicker than Vulkan.
/// Our package holds only where to get it (`cuda.json`, build.py): most PCs have another card.
#[derive(Clone, Debug, Deserialize)]
struct Cuda {
    /// of llama.cpp and what is changed in it; one that does not fit the engine here is not used
    version: String,
    engine: Piece,
    /// NVIDIA's own files
    runtime: Piece,
}

impl Cuda {
    /// what stands for having tried it: this version, with the ways to fit that there are now
    fn mark(&self) -> String {
        format!("{} muat", self.version)
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Piece {
    url: String,
    size: u64,
    sum: String,
}

/// is it a card that this engine is made for? (GTX 750, 850M, 950M and 960M are older ones)
fn cuda_card(name: &str) -> bool {
    static A: std::sync::OnceLock<regex_lite::Regex> = std::sync::OnceLock::new();
    A.get_or_init(|| {
        regex_lite::Regex::new(
            r"(?i)\b(GTX\s*(950|960|(965|970|980)M?)|Quadro M(2000|[3-6]000)M?|Tesla M(4|6|40|60))\b",
        )
        .unwrap()
    })
    .is_match(name)
        && !name.to_lowercase().contains("quadro m2000m")
}

const TRYING: &str = "Saya sedang mencoba model mana yang paling cocok untuk laptop ini, jadi belum bisa menjawab. Beberapa menit lagi saya kabari di sini";

/// what counts as fast enough here; build/asisten/nyata.py asks for less where there is no graphics card
fn fast() -> f64 {
    std::env::var("ASISTEN_FAST")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(FAST)
}

pub struct Pack {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// what the graphics card holds when all of it fits there: its layers, the talk, its eyes (MB); and how much of it
    /// is read for every word
    pub card: u32,
    pub reads: u32,
    /// a mixture of experts, most of which stay in the PC's memory: how much of that the PC needs (GB). 0: no such one
    pub ram: u32,
    /// is only fetched when the person asks for it on the page
    pub asked: bool,
    /// (at a fixed revision: the one that is newest there may be another file tomorrow, which then counts as broken)
    /// its files: the address, how many bytes, and their SHA-256. The one with "mmproj" in its name are its eyes; "mtp"
    /// is a small helper that guesses the next words, which the model then only has to check: the same text, sooner
    pub files: &'static [(&'static str, u64, &'static str)],
}

/// the most capable first (build/asisten: what they do with chats like the ones here)
pub static PACKS: &[Pack] = &[
    Pack {
        id: "qwen4-35b",
        name: "Qwen4 35B A3B",
        about: "paling pandai menjawab dan memakai alat, tapi besar: perlu RAM 24 GB. Kecepatannya baru diketahui setelah dicoba di laptop ini",
        card: 3300,
        reads: 2600,
        ram: 24,
        asked: true,
        files: &[
            ("https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/000278c8a722447ea7b509cf2e36d154dba41f2b/UD-IQ2_XXS/Qwen4-35B-A3B-UD-IQ2_XXS-00001-of-00002.gguf", 11_876_524_128, "a3279790ac5ed52479275f9d7877f473f98261620541184d51a46d4414e2cc3b"),
            ("https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/000278c8a722447ea7b509cf2e36d154dba41f2b/UD-IQ2_XXS/Qwen4-35B-A3B-UD-IQ2_XXS-00002-of-00002.gguf", 11_520_258_240, "419b93856e79a6f2338160d98d3b6b75042c57786af92c3010405b7b808dc4b4"),
            ("https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/000278c8a722447ea7b509cf2e36d154dba41f2b/mmproj-F16.gguf", 899_283_200, "3805de49141d2695d7d399ec67766b9f9d9b5f7b00050c1f3e78b3793be77ac6"),
        ],
    },
    Pack {
        id: "gemma4-26b",
        name: "Gemma 4 26B A4B",
        about: "jauh lebih pintar dari E4B (26 miliar parameter, 4 miliar aktif per kata, format Q4_0 + penebak kata): perlu RAM 16 GB ke atas, lancar di kartu grafis 4 GB. Bisa melihat gambar",
        card: 2150,
        reads: 2350,
        ram: 16,
        asked: true,
        files: &[
            ("https://huggingface.co/unsloth/gemma-4-26B-A4B-it-qat-GGUF/resolve/7b92b5b28818151e8669af2e45e88d6086f490dd/gemma-4-26B-A4B-it-qat-UD-Q4_K_XL.gguf", 14_249_047_104, "a7c5bc715f5ff8e99a3e8901ce7d2b42b402c669bf24f7c5250747633d0f5891"),
            ("https://huggingface.co/unsloth/gemma-4-26B-A4B-it-qat-GGUF/resolve/7b92b5b28818151e8669af2e45e88d6086f490dd/mmproj-F16.gguf", 1_193_058_784, "d00f211a7d4f7fb19bd9b75d8e9342eccffb5920b08fd9562167560fdfcc5dd1"),
            ("https://huggingface.co/unsloth/gemma-4-26B-A4B-it-qat-GGUF/resolve/7b92b5b28818151e8669af2e45e88d6086f490dd/mtp-gemma-4-26B-A4B-it.gguf", 251_939_328, "7272d97595f0d4c74bd7b623492b7dbdaafd8b7c72f329a8270ba4eca68f768a"),
        ],
    },
    Pack {
        id: "gemma4-e4b",
        name: "Gemma 4 E4B",
        about: "pilihan utama untuk kartu grafis 4 GB: lancar berbahasa Indonesia, bisa melihat gambar",
        card: 3150,
        reads: 2620,
        ram: 0,
        asked: false,
        files: &[
            ("https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265/gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf", 4_215_695_776, "df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3"),
            ("https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265/mmproj-F16.gguf", 990_372_672, "6a255159ee4b01b304f633a57f017dd7d5a69d30fff52abb2614bf0813cef034"),
            ("https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265/mtp-gemma-4-E4B-it.gguf", 59_678_016, "423074e537504b4f9ec5eafed5c639fac82c96631626efccacdd3c4039b20605"),
        ],
    },
    Pack {
        id: "nemotron-bolt-e4b-q4",
        name: "Nemotron 3.5 Bolt E4B (Q4_0)",
        about: "dari NVIDIA, format Q4_0 yang muat penuh dan paling kencang di kartu grafis 4 GB (termasuk NVIDIA Maxwell) dengan penebak kata: lebih teliti memakai alat dan mencatat dari chat, bisa melihat gambar",
        card: 3350,
        reads: 2800,
        ram: 0,
        asked: true,
        files: &[
            ("https://huggingface.co/bartowski/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF/resolve/7a243bc11b80212594a71d2ecddde5798a43e265/NVIDIA-Nemotron-3.5-Bolt-E4B-Q4_0.gguf", 5_223_863_648, "576045a32183bd9945ecf4b7b007592da8eaa9f277beb7de566101571b1b6628"),
            ("https://huggingface.co/nerun/Nemotron-3.5-Bolt-E4B-MTP-Drafter-GGUF/resolve/8257b4650a422f63f61705566887bc852ad2331f/Nemotron-3.5-Bolt-E4B-MTP-Q8_0.gguf", 98_674_208, "ee04f06471f441ce7ea58457f27d2b0cae6465d956460ed72fe5acf77ae97d7c"),
            ("https://huggingface.co/unsloth/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF/resolve/b738967d6da3441a7d1c71fcec15e49e32e16ecd/mmproj-F16.gguf", 990_373_568, "6bc77b7ac2b62cf61bc86757605e45e39f6345373f0a6b76cc5b1ed97f2e233e"),
        ],
    },
    Pack {
        id: "nemotron-bolt-e4b",
        name: "Nemotron 3.5 Bolt E4B",
        about: "dari NVIDIA, dilatih dari Gemma 4 E4B: paling teliti memakai alat dan mencatat dari chat, bisa melihat gambar. Tidak muat seluruhnya di kartu grafis 4 GB, jadi lebih lambat di sana",
        card: 3990,
        reads: 3460,
        ram: 0,
        asked: true,
        files: &[
            ("https://huggingface.co/unsloth/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF/resolve/b738967d6da3441a7d1c71fcec15e49e32e16ecd/NVIDIA-Nemotron-3.5-Bolt-E4B-UD-Q4_K_XL.gguf", 5_060_482_240, "84ff34f5834b929043f5ae74799e8d562d4056998f6a5923ceb44831e8ad84d6"),
            ("https://huggingface.co/nerun/Nemotron-3.5-Bolt-E4B-MTP-Drafter-GGUF/resolve/8257b4650a422f63f61705566887bc852ad2331f/Nemotron-3.5-Bolt-E4B-MTP-Q8_0.gguf", 98_674_208, "ee04f06471f441ce7ea58457f27d2b0cae6465d956460ed72fe5acf77ae97d7c"),
            ("https://huggingface.co/unsloth/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF/resolve/b738967d6da3441a7d1c71fcec15e49e32e16ecd/mmproj-F16.gguf", 990_373_568, "6bc77b7ac2b62cf61bc86757605e45e39f6345373f0a6b76cc5b1ed97f2e233e"),
        ],
    },
    // the same, pressed smaller by AtomicChat: as good in the trial (build/asisten/uji.txt)
    Pack {
        id: "nemotron-bolt-e4b-kecil",
        name: "Nemotron 3.5 Bolt E4B, versi kecil",
        about: "Nemotron yang dipadatkan (IQ4_XS): hampir seteliti yang besar, dan lebih longgar di kartu grafis 4 GB. Bisa melihat gambar",
        card: 3410,
        reads: 2880,
        ram: 0,
        asked: true,
        files: &[
            ("https://huggingface.co/AtomicChat/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF/resolve/0a56066026514e99eaca8d72c7a2aa7486308d4b/NVIDIA-Nemotron-3.5-Bolt-E4B-AD-IQ4_XS.gguf", 4_480_775_456, "9522209ad6d3e43c767a778c92c1ef4c836dc1b7155202af60e17dbdfa6067b9"),
            ("https://huggingface.co/nerun/Nemotron-3.5-Bolt-E4B-MTP-Drafter-GGUF/resolve/8257b4650a422f63f61705566887bc852ad2331f/Nemotron-3.5-Bolt-E4B-MTP-Q8_0.gguf", 98_674_208, "ee04f06471f441ce7ea58457f27d2b0cae6465d956460ed72fe5acf77ae97d7c"),
            ("https://huggingface.co/AtomicChat/NVIDIA-Nemotron-3.5-Bolt-E4B-GGUF/resolve/0a56066026514e99eaca8d72c7a2aa7486308d4b/mmproj-NVIDIA-Nemotron-3.5-Bolt-E4B-F16.gguf", 990_373_664, "0035614a946f6a2a3030f54d1745552a787acec3ece6f54739d87124008490ed"),
        ],
    },
    // (1 January 2027, build/asisten/uji.txt: as good at its tasks as the Gemma that it was made from, a little worse at
    // noting things down from chats)
    Pack {
        id: "sealion-e2b",
        name: "SEA-LION v5 E2B",
        about: "dari AI Singapore, Gemma 4 E2B yang dilatih lagi untuk bahasa Indonesia dan tetangganya: ringan, di uji kami setara Gemma 4 E2B untuk mengerjakan permintaan, tapi sedikit kurang teliti mencatat dari chat; berpikir dulu sebelum menjawab. Bisa melihat gambar",
        card: 1950,
        reads: 1600,
        ram: 0,
        asked: true,
        files: &[
            ("https://huggingface.co/aisingapore/Gemma-SEA-LION-v5-E2B-GGUF/resolve/159dcc2fe2b9d998339dd36fc5721abe2f28c3a5/Gemma-SEA-LION-v5-E2B-Q4_K_M.gguf", 3_427_875_808, "f526c36f5df7733c3bc346ba19ca2b25c6a5d34bb972a8e200699d45504fd76e"),
            ("https://huggingface.co/aisingapore/Gemma-SEA-LION-v5-E2B-GGUF/resolve/159dcc2fe2b9d998339dd36fc5721abe2f28c3a5/mmproj-Gemma-SEA-LION-v5-E2B-F16.gguf", 985_654_368, "5fd5a20966258fc65899eabc45bccb879ba4c45327a8721f0e7dbd29939dfda6"),
        ],
    },
    Pack {
        id: "gemma4-e2b",
        name: "Gemma 4 E2B",
        about: "lebih kecil dan lebih cepat, untuk PC tanpa kartu grafis; berpikir dulu sebelum menjawab dan mencatat (bisa dimatikan di atas)",
        card: 1750,
        reads: 1450,
        ram: 0,
        asked: false,
        files: &[
            ("https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf", 2_620_370_976, "e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889"),
            ("https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/mmproj-F16.gguf", 985_654_080, "13c8966d1635d02e6727f27402880614906fa291850c07feda18dbcddf2291b6"),
            ("https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/mtp-gemma-4-E2B-it.gguf", 59_235_648, "586f2460b909008640981ec34060aa864e03c144fbabfb3173c4335087e4aae0"),
        ],
    },
];

/// what hears voice messages: small enough for the processor alone, so that the graphics card stays free for the other
pub static EARS: &[Pack] = &[
    Pack {
        id: "pendengaran-besar",
        name: "Qwen3-ASR 1.7B",
        about: "mengubah pesan suara menjadi tulisan, 30 bahasa (4-bit: hampir 2x lebih cepat dan 1 GB lebih hemat RAM)",
        card: 0,
        reads: 0,
        ram: 0,
        asked: false,
        files: &[
            ("https://huggingface.co/getonit/Qwen3-ASR-1.7B-Q4_0-GGUF/resolve/bdff9f9b31f387d6eb797a8d827c08904048c57c/Qwen3-ASR-1.7B-Q4_0.gguf", 1_229_449_152, "adf2c487fcce3993bb30c9406748f5ef111a3a28b0a6c26f34223185011427c7"),
            ("https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf", 355_709_376, "24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883"),
        ],
    },
    Pack {
        id: "pendengaran",
        name: "Qwen3-ASR 0.6B",
        about: "untuk PC dengan RAM kecil; salah dengar kira-kira dua kali lebih sering",
        card: 0,
        reads: 0,
        ram: 0,
        asked: false,
        files: &[
            ("https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/Qwen3-ASR-0.6B-Q8_0.gguf", 804_749_536, "05c9e10cecb37f6fc0cac0e786195dba82f12c15021f0b8a09473dbf3b6f090d"),
            ("https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/mmproj-Qwen3-ASR-0.6B-Q8_0.gguf", 214_392_544, "3b5e371a03e7d14bc1b5a66f38ff3c5eec3a99b3f96deb72b3814da9adafb16d"),
        ],
    },
];

/// "2,5 GB"
pub fn gb(n: u64) -> String {
    format!("{:.1} GB", n as f64 / 1e9).replace('.', ",")
}

/// which of them hears on this PC: the better one takes about 1.6 GB of memory while it listens
pub fn ears_here() -> &'static Pack {
    let much = crate::util::memory().is_some_and(|m| m >= 12_000_000_000);
    &EARS[usize::from(!much)]
}

impl Pack {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.1).sum()
    }
}

/// the SHA-256 of a file
fn sum_of(file: &Path) -> Result<String, String> {
    let mut f = fs::File::open(file).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut b = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut b).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(crate::update::hex(&h.finalize()));
        }
        h.update(&b[..n]);
    }
}

/// How long an ordinary answer takes, in seconds: 500 tokens to read, 150 to write. (The engine keeps what it read: of the
/// 5,000 tokens before a question, the next one reads 100 to 300 anew, and the first of a talk some 2,000.)
fn waits(speed: f64, reads: f64) -> f64 {
    let read = if reads > 0.0 { 500.0 / reads } else { 5.0 };
    read + 150.0 / speed.max(0.01)
}

/// the graphics card and its memory (MB), from what the engine lists; not that of the one inside the processor, which is
/// the PC's own, if there is another
fn card_of(list: &str) -> Option<(String, u32)> {
    let l: Vec<(bool, String, u32)> = list
        .lines()
        .filter_map(|l| {
            // "  Vulkan0: NVIDIA GeForce GTX 980M (4096 MiB, 3800 MiB free)"
            let (name, rest) = l.rsplit_once(" (")?;
            let mb = rest.split_once(" MiB,")?.0.trim().parse().ok()?;
            let n = name.to_lowercase();
            if n.contains("llvmpipe") {
                return None;
            }
            let own =
                !(n.contains("intel") && !n.contains("arc") || n.ends_with("radeon graphics"));
            let name = name.split_once(": ").map_or(name, |n| n.1).trim();
            Some((own, name.to_string(), mb))
        })
        .collect();
    let any = l.iter().any(|c| c.0);
    l.into_iter()
        .filter(|c| c.0 || !any)
        .map(|c| (c.1, c.2))
        .max_by_key(|c| c.1)
}

/// the files of an archive, into one folder
fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    let f = fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = e
            .enclosed_name()
            .filter(|_| !e.is_dir())
            .map(|p| name_of(&p))
        else {
            continue;
        };
        let mut o = fs::File::create(to.join(name)).map_err(|e| e.to_string())?;
        std::io::copy(&mut e, &mut o).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

/// all GGUF files in a folder, and in those within it, so many deep
fn ggufs(folder: &Path, deep: usize) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .take(2000)
    {
        let p = e.path();
        if p.is_dir() {
            if deep > 0 && !name_of(&p).starts_with('.') {
                out.extend(ggufs(&p, deep - 1));
            }
        } else if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
        {
            out.push(p);
        }
    }
    out.sort();
    out.truncate(200);
    out
}

/// those of them that are models by themselves: no helpers, and of one in several parts the first
pub fn models_in(folder: &Path, deep: usize) -> Vec<PathBuf> {
    static PART: std::sync::OnceLock<regex_lite::Regex> = std::sync::OnceLock::new();
    let part =
        PART.get_or_init(|| regex_lite::Regex::new(r"(?i)-(\d{5})-of-\d{5}\.gguf$").unwrap());
    let mut l = ggufs(folder, deep);
    l.retain(|p| {
        let n = name_of(p);
        !helper(&n) && part.captures(&n).map_or(true, |c| &c[1] == "00001")
    });
    l
}

/// a file that goes with a model, and is none itself
fn helper(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("mmproj") || n.starts_with("mtp-")
}

/// how many tokens a second another model would write here, told from one that was measured (`speed`): what fits on the
/// card is read as fast as that one was, the rest from the PC's memory (`ram`, GB a second)
fn guess(known: &Pack, speed: f64, other: &Pack, room: u32, ram: f64) -> f64 {
    let card = f64::from(known.reads) * speed;
    let over = f64::from(other.card.saturating_sub(room)).min(other.reads.into());
    let on = f64::from(other.reads) - over;
    1.0 / (on / card + over / (ram * 1000.0))
}

/// how fast this PC's memory is read by a few threads, in GB a second; the engine reaches about two thirds of it
fn ram_speed() -> f64 {
    let n = std::thread::available_parallelism()
        .map_or(2, |n| n.get() / 2)
        .clamp(1, 8);
    const WORDS: usize = 6 << 20;
    let mut l: Vec<Vec<u64>> = (0..n).map(|i| vec![i as u64 + 1; WORDS]).collect();
    let t = Instant::now();
    std::thread::scope(|s| {
        for v in &mut l {
            s.spawn(|| {
                for _ in 0..3 {
                    std::hint::black_box(v.iter().fold(0u64, |a, x| a.wrapping_add(*x)));
                }
            });
        }
    });
    (n * 3 * WORDS * 8) as f64 / 1e9 / t.elapsed().as_secs_f64().max(1e-6)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Phase {
    /// no model yet
    #[default]
    #[serde(rename = "kosong")]
    None,
    #[serde(rename = "mengunduh")]
    Fetching,
    #[serde(rename = "memuat")]
    Loading,
    #[serde(rename = "mengukur")]
    Measuring,
    #[serde(rename = "siap")]
    Ready,
    #[serde(rename = "gagal")]
    Failed,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    pub phase: Phase,
    /// the one that runs, or is being fetched
    pub model: String,
    pub got: u64,
    pub size: u64,
    pub why: String,
    /// tokens a second, by model, as measured on this PC
    pub speeds: BTreeMap<String, f64>,
    /// models that are faster here without their helper
    pub alone: Vec<String>,
    /// how a mixture of experts runs best here, by model (`WAYS`)
    pub ways: BTreeMap<String, String>,
    /// how many tokens a second it reads, as last seen; 0: not known yet
    pub reads: f64,
    /// models that answer sooner here when their helper guesses two words at a time (kept for older kecepatan.json)
    pub two: Vec<String>,
    /// how many words a model's MTP helper guesses at a time here (2..=4); absent falls back to `two` or 1
    pub draft: BTreeMap<String, u8>,
    /// models that write sooner here when words of the text itself are guessed
    pub again: Vec<String>,
    /// models that answer sooner here with their talk in 8 bits
    pub eight: Vec<String>,
    /// models that answer sooner here with the engine for older NVIDIA cards
    pub cuda: Vec<String>,
    /// what a model goes without to fit on the card with that one: `TIGHT`
    pub tight: BTreeMap<String, u8>,
    /// the engine for older cards that was tried last (`Cuda::version`)
    pub cuda_tried: String,
    /// what was measured last, for the page
    pub trials: Vec<String>,
    /// its memory was too full once: more of it is left free
    pub spare: bool,
    /// why the graphics card is not used, if there is one
    pub no_card: String,
    /// the memory of the graphics card, once it was asked for
    #[serde(skip)]
    room: Option<u32>,
    /// its name
    #[serde(skip)]
    card: String,
    /// what it runs on, in the engine's words
    pub device: String,
    /// how long a talk may be, in tokens
    pub ctx: usize,
    /// can it see and hear?
    pub eyes: bool,
    pub ears: bool,
}

pub struct Engine {
    /// what it can run besides the person's own files
    packs: &'static [Pack],
    exe: PathBuf,
    dir: PathBuf,
    /// a folder of the person's own with models, or nothing
    more: Mutex<PathBuf>,
    log: PathBuf,
    port: u16,
    key: String,
    st: Mutex<State>,
    child: Mutex<Option<Child>>,
    /// one at a time: starting and changing the model
    turn: Mutex<()>,
    stop_fetching: AtomicBool,
    /// people who wait for an answer; the reading of chats lets them go first
    pub talking: AtomicUsize,
    pub reading: Arc<AtomicBool>,
    used: AtomicU64,
    /// how often it ended by itself
    died: AtomicUsize,
    /// the models are being tried: another one in between would end the trial, as if the graphics card had failed
    trying: AtomicBool,
    /// the person lets a model think that does it well
    thinks: AtomicBool,
}

/// Models that note and answer better when they think first, and are quick enough for it.
fn better_thinking(model: &str) -> bool {
    model
        .to_lowercase()
        .replace('_', "-")
        .contains("gemma4-e2b")
        || ["gemma-4-e2b", "bolt-e2b", "sealion-e2b", "sea-lion-v5-e2b"]
            .iter()
            .any(|n| model.to_lowercase().contains(n))
}

/// Thinking first also helps larger models when this PC writes fast enough for it (>= 35 tok/s) and is plugged in;
/// on battery only the small models above keep thinking so extra tokens do not drain the laptop.
fn may_think_here(model: &str, speed: f64, on_battery: bool) -> bool {
    better_thinking(model) || (!on_battery && speed >= 35.0)
}

impl Engine {
    pub fn new(
        packs: &'static [Pack],
        exe: PathBuf,
        dir: PathBuf,
        log: PathBuf,
        port: u16,
    ) -> Arc<Engine> {
        let _ = fs::create_dir_all(&dir);
        let known: Value = fs::read(dir.join("kecepatan.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Arc::new(Engine {
            packs,
            exe,
            dir,
            more: Default::default(),
            log,
            port,
            key: random_token(24),
            st: Mutex::new(State {
                speeds: serde_json::from_value(known["speeds"].clone()).unwrap_or_default(),
                alone: serde_json::from_value(known["alone"].clone()).unwrap_or_default(),
                ways: serde_json::from_value(known["ways"].clone()).unwrap_or_default(),
                reads: known["reads"].as_f64().unwrap_or(0.0),
                two: serde_json::from_value(known["two"].clone()).unwrap_or_default(),
                draft: serde_json::from_value(known["draft"].clone()).unwrap_or_default(),
                again: serde_json::from_value(known["again"].clone()).unwrap_or_default(),
                eight: serde_json::from_value(known["eight"].clone()).unwrap_or_default(),
                cuda: serde_json::from_value(known["cuda"].clone()).unwrap_or_default(),
                tight: serde_json::from_value(known["tight"].clone()).unwrap_or_default(),
                cuda_tried: known["cuda_tried"].as_str().unwrap_or("").into(),
                trials: serde_json::from_value(known["trials"].clone()).unwrap_or_default(),
                spare: known["spare"].as_bool().unwrap_or(false),
                no_card: known["no_card"].as_str().unwrap_or("").into(),
                ..State::default()
            }),
            child: Mutex::new(None),
            turn: Mutex::new(()),
            stop_fetching: AtomicBool::new(false),
            talking: AtomicUsize::new(0),
            reading: Default::default(),
            used: AtomicU64::new(0),
            died: AtomicUsize::new(0),
            trying: AtomicBool::new(false),
            thinks: AtomicBool::new(false),
        })
    }

    pub fn state(&self) -> State {
        self.st.lock().unwrap().clone()
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.st.lock().unwrap())
    }

    pub fn there(&self) -> bool {
        self.exe.exists()
    }

    fn files_of(p: &Pack) -> Vec<(PathBuf, &'static str, u64, &'static str)> {
        p.files
            .iter()
            .map(|(u, n, h)| {
                let name = u.rsplit('/').next().unwrap_or("");
                (
                    // "mmproj-F16.gguf" is called that for every model
                    if name.starts_with("mmproj-F16") {
                        PathBuf::from(format!("mmproj-{}.gguf", p.id))
                    } else if name.contains("-MTP-") {
                        PathBuf::from(format!("mtp-{}.gguf", p.id))
                    } else {
                        PathBuf::from(name)
                    },
                    *u,
                    *n,
                    *h,
                )
            })
            .collect()
    }

    /// is this model on the disk?
    pub fn has(&self, id: &str) -> bool {
        match self.packs.iter().find(|p| p.id == id) {
            Some(p) => Engine::files_of(p)
                .iter()
                // it works without its small helper, as one does that was fetched before there was any
                .all(|f| self.dir.join(&f.0).is_file() || name_of(&f.0).starts_with("mtp-")),
            None => self
                .own()
                .iter()
                .any(|f| Some(f.as_str()) == id.strip_prefix("file:")),
        }
    }

    /// files that the person put there: any GGUF that is not one of ours
    pub fn own(&self) -> Vec<String> {
        let ours: Vec<PathBuf> = PACKS
            .iter()
            .chain(EARS)
            .flat_map(|p| Engine::files_of(p).into_iter().map(|f| f.0))
            .collect();
        let mut l: Vec<String> = models_in(&self.dir, 0)
            .iter()
            .filter_map(|p| p.file_name().map(PathBuf::from))
            .filter(|n| {
                !ours.contains(n)
                    && !n
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with("qwen3-asr-")
            })
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        l.sort();
        let more = self.more.lock().unwrap().clone();
        if !more.as_os_str().is_empty() && more != self.dir {
            // with the whole address: they are used where they are
            let there = models_in(&more, 3).into_iter();
            let mut there: Vec<String> = there
                .filter(|p| p.parent() != Some(self.dir.as_path()))
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            there.sort();
            l.append(&mut there);
        }
        l
    }

    /// where the person keeps models of their own
    pub fn look_in(&self, folder: &str) {
        *self.more.lock().unwrap() = PathBuf::from(folder);
    }

    /// everything that can be chosen, for the page
    pub fn choices(&self) -> Vec<Value> {
        let st = self.state();
        let mut l: Vec<Value> = self
            .packs
            .iter()
            .map(|p| {
                json!({"id": p.id, "name": p.name, "about": p.about, "here": self.has(p.id), "asked": p.asked,
                       "size": p.size(), "speed": st.speeds.get(p.id), "ways": self.ways_for(p.id).len()})
            })
            .collect();
        for f in self.own() {
            let id = format!("file:{f}");
            l.push(json!({"id": id, "name": f.trim_end_matches(".gguf"), "about": "file Anda sendiri", "here": true, "own": true,
                          "size": fs::metadata(self.dir.join(&f)).map_or(0, |m| m.len()), "speed": st.speeds.get(&id), "ways": self.ways_for(&id).len()}));
        }
        l
    }

    pub fn name_of(&self, id: &str) -> String {
        self.packs.iter().find(|p| p.id == id).map_or_else(
            || {
                let n = name_of(Path::new(id.trim_start_matches("file:")));
                n.trim_end_matches(".gguf").to_string()
            },
            |p| p.name.to_string(),
        )
    }

    /// the eyes that go with a model of the person's own: "mmproj-<the same beginning>" beside it, or whichever there is
    /// where a model has a folder to itself
    fn eyes_of(&self, main: &Path) -> Option<PathBuf> {
        let folder = main.parent()?;
        let parts = |n: &str| -> Vec<String> {
            n.to_lowercase()
                .split(['-', '.', '_', ' '])
                .map(str::to_string)
                .collect()
        };
        let mine = parts(&main.file_name()?.to_string_lossy());
        let all: Vec<PathBuf> = ggufs(folder, 0)
            .into_iter()
            .filter(|p| name_of(p).to_lowercase().contains("mmproj"))
            .collect();
        // "7b", "4b": those of another size do not fit, however alike the rest is
        let size = |w: &&String| {
            w.strip_suffix('b')
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        };
        let like = |p: &PathBuf| {
            let its: Vec<String> = parts(&name_of(p));
            if let (Some(a), Some(b)) = (its.iter().find(size), mine.iter().find(size)) {
                if a != b {
                    return 0;
                }
            }
            (0..its.len())
                .map(|i| {
                    its[i..]
                        .iter()
                        .zip(&mine)
                        .take_while(|(a, b)| a == b)
                        .count()
                })
                .max()
                .unwrap_or(0)
        };
        let alone = || folder != self.dir && models_in(folder, 0).len() == 1;
        all.iter()
            .filter(|p| like(p) >= 2)
            .max_by_key(|p| like(p))
            .or_else(|| all.first().filter(|_| alone()))
            .cloned()
    }

    fn mind(&self) -> Mind {
        let s = self.state();
        let speed = s.speeds.get(&s.model).copied().unwrap_or(0.0);
        let thinks = self.thinks.load(Ordering::Relaxed)
            && may_think_here(&s.model, speed, crate::util::on_battery());
        Mind {
            url: format!("http://127.0.0.1:{}/v1", self.port),
            key: self.key.clone(),
            model: s.model,
            local: true,
            thinks,
        }
    }

    pub fn think(&self, on: bool) {
        self.thinks.store(on, Ordering::Relaxed);
    }

    /// the running model, started if need be. Blocks.
    pub fn ready(&self, model: &str) -> Result<Mind, String> {
        if self.trying.load(Ordering::SeqCst) {
            return Err(TRYING.into());
        }
        self.run(model)
    }

    fn run(&self, model: &str) -> Result<Mind, String> {
        self.used.store(crate::util::now_secs(), Ordering::Relaxed);
        if self.alive() && self.state().model == model {
            return Ok(self.mind());
        }
        let _one = self.turn.lock().unwrap();
        if self.alive() && self.state().model == model {
            return Ok(self.mind());
        }
        // it ran, and is gone: an old driver may take it down again and again
        let gone = self.state().phase == Phase::Ready
            && self
                .child
                .lock()
                .unwrap()
                .as_mut()
                .is_some_and(|c| !matches!(c.try_wait(), Ok(None)));
        if gone && self.without_cuda(model, "it ended by itself") {
        } else if gone && self.died.fetch_add(1, Ordering::SeqCst) >= 1 && self.on_card() {
            self.without_card("mesin AI-nya berhenti sendiri berkali-kali di situ");
        }
        self.start(model)?;
        Ok(self.mind())
    }

    /// does it run right now?
    pub fn alive(&self) -> bool {
        self.st.lock().unwrap().phase == Phase::Ready
            && match &mut *self.child.lock().unwrap() {
                Some(c) => matches!(c.try_wait(), Ok(None)),
                None => false,
            }
    }

    /// Asleep, it still holds on to the graphics card, which then never rests: after a while without a question it ends
    /// altogether, and starts again with the next one.
    pub fn rest(&self) {
        let quiet = crate::util::now_secs().saturating_sub(self.used.load(Ordering::Relaxed));
        if quiet < REST_ON_BATTERY
            || quiet < REST && !crate::util::on_battery()
            || self.busy_talking()
            || self.trying.load(Ordering::SeqCst)
        {
            return;
        }
        let Ok(_one) = self.turn.try_lock() else {
            return;
        };
        if self.alive() {
            println!("nobody asked for {} minutes: the engine rests", quiet / 60);
            self.stop();
            self.set(|s| s.phase = Phase::None);
        }
    }

    pub fn stop(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// it ran and ended by itself, or did not want to start
    pub fn down(&self) -> bool {
        match self.state().phase {
            Phase::Failed => true,
            Phase::Ready => !self.alive(),
            _ => false,
        }
    }

    /// It runs, but could not work something out, and would not from now on either: the next question starts it anew.
    /// Each time with less that can go wrong: more of the card's memory left free, then without the card, then without
    /// the helper that guesses words.
    pub fn gave_up(&self, why: &str) {
        let _one = self.turn.lock().unwrap();
        self.stop();
        if self.without_cuda(&self.state().model, why) {
            return;
        }
        if self.on_card() {
            if !self.leave_more() {
                self.without_card(why);
            }
            return;
        }
        let id = self.state().model;
        if !self.state().alone.contains(&id) {
            println!("{id} goes on without its helper: {why}");
            self.set(|s| s.alone.push(id));
            self.note();
        }
    }

    /// it read so fast just now
    pub fn read_at(&self, speed: f64) {
        if speed > 0.0 {
            let was = self.state().reads;
            self.set(|s| s.reads = speed.round());
            if (was - speed).abs() > was * 0.2 {
                self.note();
            }
        }
    }

    /// does it take minutes here to read a long talk?
    pub fn slow_reader(&self) -> bool {
        let r = self.state().reads;
        r > 0.0 && r < 250.0
    }

    /// Leaves more of the graphics card's memory free, for the screen and what else needs it. false: it does already.
    fn leave_more(&self) -> bool {
        if self.state().spare {
            return false;
        }
        println!("more of the graphics card's memory is left free");
        self.set(|s| s.spare = true);
        self.note();
        true
    }

    /// Ends it, also where it hangs, and starts it anew. Blocks.
    pub fn restart(&self, model: &str) -> Result<(), String> {
        if self.trying.load(Ordering::SeqCst) {
            return Err(TRYING.into());
        }
        let Ok(_one) = self.turn.try_lock() else {
            return Err("AI-nya sedang dinyalakan. Tunggu sebentar".into());
        };
        println!("the engine is started again, as the person wishes");
        self.died.store(0, Ordering::SeqCst);
        self.used.store(crate::util::now_secs(), Ordering::Relaxed);
        self.start(model)
    }

    fn on_card(&self) -> bool {
        !std::ptr::eq(self.packs, EARS) && self.state().no_card.is_empty() && self.room() > 0
    }

    /// from now on without the graphics card; what was measured with it does not count any more
    fn without_card(&self, why: &str) {
        println!("the graphics card is not used any more: {why}");
        self.set(|s| {
            s.no_card = why.chars().take(200).collect();
            s.speeds.clear();
            s.alone.clear();
            s.ways.clear();
            s.two.clear();
            s.draft.clear();
            s.again.clear();
            s.eight.clear();
            s.cuda.clear();
            s.tight.clear();
            s.room = Some(0);
        });
        self.note();
    }

    /// what was found out about this PC, for the next time
    fn note(&self) {
        let s = self.state();
        let _ = fs::write(
            self.dir.join("kecepatan.json"),
            serde_json::to_vec_pretty(
                &json!({"speeds": s.speeds, "alone": s.alone, "ways": s.ways, "two": s.two, "draft": s.draft, "again": s.again, "eight": s.eight, "cuda": s.cuda, "tight": s.tight, "cuda_tried": s.cuda_tried, "trials": s.trials, "spare": s.spare, "reads": s.reads, "no_card": s.no_card}),
            )
            .unwrap_or_default(),
        );
    }

    /// how many words a model's external MTP helper should draft (falls back to legacy `two` from older kecepatan.json)
    fn draft_of(&self, id: &str) -> u8 {
        let s = self.state();
        s.draft
            .get(id)
            .copied()
            .unwrap_or_else(|| if s.two.iter().any(|m| m == id) { 2 } else { 1 })
    }

    /// the ways that there are for a model; none where all goes on the card or to the processor
    fn ways_for(&self, model: &str) -> Vec<Way> {
        let Some(main) = self.main_file(model).filter(|m| is_mixture(m)) else {
            return vec![];
        };
        WAYS.iter()
            .filter(|w| !w.guess || guesses(&main))
            .copied()
            .collect()
    }

    fn main_file(&self, model: &str) -> Option<String> {
        match self.packs.iter().find(|p| p.id == model) {
            Some(p) => Engine::files_of(p)
                .into_iter()
                .map(|f| name_of(&f.0))
                .find(|n| !helper(n)),
            None => Some(name_of(Path::new(model.trim_start_matches("file:")))),
        }
    }

    fn way_of(&self, model: &str, file: &str) -> Way {
        let best = self.state().ways.get(model).cloned().unwrap_or_default();
        let l = || WAYS.iter().filter(|w| !w.guess || guesses(file));
        *l().find(|w| w.id == best)
            .or(l().next())
            .unwrap_or(&WAYS[1])
    }

    /// starts a model, on the processor alone if it does not run on the graphics card
    fn start(&self, model: &str) -> Result<(), String> {
        if !self.on_card() {
            return self.start_on(model, false);
        }
        let mut first = self.start_on(model, true);
        if let Err(e) = &first {
            if self.without_cuda(model, e) {
                first = self.start_on(model, true);
            }
        }
        let mut why = match first {
            Err(e) if self.has(model) => e,
            r => return r,
        };
        // a mixture of experts: another way may take less of the card
        for w in self.ways_for(model) {
            if self.state().ways.get(model).is_some_and(|x| x == w.id) || w.guess && !w.cache {
                continue;
            }
            println!("{model}: {why}; now as \"{}\"", w.id);
            self.set(|s| {
                s.ways.insert(model.into(), w.id.into());
            });
            match self.start_on(model, true) {
                Ok(()) => {
                    self.note();
                    return Ok(());
                }
                Err(e) => why = e,
            }
        }
        println!("{model} does not run on the graphics card: {why}");
        self.start_on(model, false)?;
        self.without_card(&why);
        Ok(())
    }

    fn start_on(&self, model: &str, card: bool) -> Result<(), String> {
        self.stop();
        if !self.has(model) {
            return Err("modelnya belum diunduh".into());
        }
        let name = match self.packs.iter().find(|p| p.id == model) {
            Some(p) => Engine::files_of(p)
                .into_iter()
                .map(|f| f.0.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            None => {
                let f = model.trim_start_matches("file:").to_string();
                let eyes = self.eyes_of(&self.dir.join(&f));
                let eyes = eyes.map(|e| e.to_string_lossy().into_owned());
                std::iter::once(f).chain(eyes).collect()
            }
        };
        let file = |n: &str| name_of(Path::new(n));
        let of = |w: &str| name.iter().find(|n| file(n).to_lowercase().contains(w));
        let (eyes, quick) = (of("mmproj"), of("mtp-"));
        let quick = quick.filter(|q| self.dir.join(q).is_file());
        if let Some(e) = eyes.as_ref().filter(|_| model == SMALLER_EYES.0) {
            let e = self.dir.join(e);
            if fs::metadata(&e).is_ok_and(|m| m.len() == SMALLER_EYES.1) {
                match super::eyes::smaller(&e) {
                    Ok(()) => println!("{}: in 8 bits from now on", name_of(&e)),
                    // as they are, they see just as well
                    Err(why) => println!("{}: {why}", name_of(&e)),
                }
            }
        }
        let main = name
            .iter()
            .find(|n| !helper(&file(n)))
            .ok_or("tidak ada file modelnya")?;
        self.set(|s| {
            s.phase = Phase::Loading;
            s.model = model.into();
            s.why.clear();
        });
        if let Some(d) = self.log.parent() {
            let _ = fs::create_dir_all(d);
        }
        // why the one before ended still stands in its own
        let _ = fs::rename(&self.log, self.log.with_extension("sebelumnya.log"));
        let log = fs::File::create(&self.log).map_err(|e| e.to_string())?;
        let cuda = self
            .cuda_exe()
            .filter(|_| card && self.state().cuda.iter().any(|m| m == model));
        let exe = cuda.as_ref().unwrap_or(&self.exe);
        let tight = cuda
            .as_ref()
            .and_then(|_| self.state().tight.get(model).copied())
            .unwrap_or(0);
        // what listens to voice notes works on the processor alone: the calls and pages go before it
        let mut c = if std::ptr::eq(self.packs, EARS) {
            crate::util::quiet_command(exe)
        } else {
            hidden_command(exe)
        };
        c.arg("-m")
            .arg(self.dir.join(main))
            .args(["--host", "127.0.0.1", "--port", &self.port.to_string()])
            .args(["--api-key", &self.key])
            .args(["-np", "1", "--jinja", "--no-ui"]);
        let mixed = !std::ptr::eq(self.packs, EARS) && is_mixture(&file(main));
        if std::ptr::eq(self.packs, EARS) {
            c.args(["-c", "4096", "--device", "none", "--no-mmproj-offload"])
                .args(["--cache-ram", "0", "--sleep-idle-seconds", "300"]);
        } else {
            if card && mixed {
                let w = self.way_of(model, &file(main));
                let spare = self.state().spare;
                if self.room() < SMALL {
                    c.env(
                        "GGML_VK_MAX_NODES_PER_SUBMIT",
                        if spare { "10" } else { "30" },
                    );
                }
                let free = if spare { "1000" } else { "400" };
                // what does not fit stays in the PC's memory, the experts first
                c.args(["--fit", "on", "--fit-target", free, "--fit-ctx", "8192"])
                    .args(way_cache_args(&w, spare));
                if cuda.is_some() {
                    c.arg("--backend-sampling");
                }
            } else if card {
                let small = self.room() < SMALL;
                let free = match (self.state().spare, small) {
                    (true, _) => "1000",
                    (_, true) if tight & LESS_FREE > 0 => "300",
                    (_, true) => "600",
                    _ => "300",
                };
                if small {
                    // Windows takes the card away from whoever keeps it busy for two seconds at a stretch ("device
                    // lost"): it gets its work in smaller pieces than the usual 100, and in very small ones once that
                    // happened. 320: a picture (280) has to fit into one of them.
                    let nodes = if self.state().spare { "10" } else { "30" };
                    c.env("GGML_VK_MAX_NODES_PER_SUBMIT", nodes);
                    // (CUDA hands over its work bit by bit by itself, and reads quicker in larger pieces)
                    // (and larger pieces need more of its memory: a model that hardly fits writes slower for it)
                    let loose = self
                        .packs
                        .iter()
                        .find(|p| p.id == model)
                        .is_some_and(|p| p.card + 1100 < self.room());
                    c.args(if cuda.is_some() && loose && !self.state().spare {
                        ["-b", "1024", "-ub", "512"]
                    } else {
                        ["-b", "512", "-ub", "320"]
                    });
                }
                // as much on the graphics card as fits, leaving a little for the screen
                c.args(["--fit", "on", "--fit-target", free, "--fit-ctx", "8192"]);
                if cuda.is_some() {
                    // large vocabularies (Gemma 4: 262k) sample faster on the card; llama.cpp disables it by itself for grammars
                    c.arg("--backend-sampling");
                }
            } else {
                c.args(["--device", "none", "--no-mmproj-offload"]);
            }
            // room for a long talk and a document
            // (talks that were read before are kept, more of them where the PC has memory to spare)
            let ram = crate::util::memory().unwrap_or(0);
            c.args([
                "-c",
                if tight & SHORTER > 0 { "8192" } else { "16384" },
                "--cache-ram",
                match ram {
                    // a mixture fills the PC's memory by itself
                    _ if mixed => "256",
                    m if m >= 24 << 30 => "4096",
                    m if m >= 20 << 30 => "2048",
                    _ => "1024",
                },
            ])
            // a quarter of an hour unused: its memory goes back
            .args(["--sleep-idle-seconds", "900"]);
        }
        c.current_dir(exe.parent().unwrap_or(Path::new(".")))
            .stdin(std::process::Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log);
        if let Some(e) = eyes {
            let e = self.dir.join(e);
            let size = fs::metadata(&e).map_or(0, |m| m.len() >> 20) as u32;
            // (made smaller, they would just fit on a card of 4 GB, and push words off it)
            let size = if model == SMALLER_EYES.0 {
                (SMALLER_EYES.1 >> 20) as u32
            } else {
                size
            };
            let takes = self
                .packs
                .iter()
                .find(|p| p.id == model)
                .map_or(0, |p| p.card);
            // a model of the person's own: its file, and room for the talk
            let takes = if takes > 0 {
                takes
            } else {
                fs::metadata(self.dir.join(main)).map_or(0, |m| m.len() >> 20) as u32 + 500
            };
            // its eyes only look now and then: they do not take the card's memory from what is read for every word
            // (on a small card running a MoE model, every spare MB goes to the hot-expert cache instead)
            if card && (takes + size > self.room() || (mixed && self.room() < SMALL)) {
                c.arg("--no-mmproj-offload");
            }
            c.arg("--mmproj").arg(e);
        }
        if !std::ptr::eq(self.packs, EARS) {
            let quick = quick.filter(|_| {
                tight & NO_HELPER == 0 && !self.state().alone.iter().any(|a| a == model)
            });
            if let Some(q) = quick {
                c.arg("-md").arg(self.dir.join(q));
            }
            let builtin_mtp = card && mixed && self.way_of(model, &file(main)).guess;
            let has_mtp = quick.is_some() || builtin_mtp;
            // ASISTEN_TEBAK, ASISTEN_KV8: for the trial
            let again = self.state().again.iter().any(|a| a == model)
                || std::env::var_os("ASISTEN_TEBAK").is_some();
            if has_mtp || again {
                let most = if quick.is_some() {
                    draft_str(self.draft_of(model))
                } else {
                    "1"
                };
                let tight_again = mixed || (cuda.is_some() && self.room() < SMALL);
                c.args(spec_args(has_mtp, again, most, tight_again, mixed));
            }
            if card && self.state().eight.iter().any(|m| m == model)
                || std::env::var_os("ASISTEN_KV8").is_some()
            {
                c.args(EIGHT);
            }
        }
        let child = c.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        *self.child.lock().unwrap() = Some(child);
        let begun = Instant::now();
        let url = format!("http://127.0.0.1:{}/health", self.port);
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
            .try_proxy_from_env(false)
            .build();
        loop {
            std::thread::sleep(Duration::from_millis(300));
            if agent.get(&url).call().is_ok() {
                break;
            }
            let ended = match &mut *self.child.lock().unwrap() {
                Some(c) => !matches!(c.try_wait(), Ok(None)),
                None => true,
            };
            if ended || begun.elapsed() > Duration::from_secs(420) {
                self.stop();
                let why = self.last_words();
                self.set(|s| {
                    s.phase = Phase::Failed;
                    s.why = why.clone();
                });
                return Err(format!("mesin AI tidak mau menyala: {why}"));
            }
        }
        // the engine itself does not say so any more in its log
        let device = match self.state().card {
            c if cuda.is_some() => format!("{c} (CUDA)"),
            c if card && !c.is_empty() => c,
            _ => "prosesor saja".into(),
        };
        let props = agent
            .get(&format!("http://127.0.0.1:{}/props", self.port))
            .set("authorization", &format!("Bearer {}", self.key))
            .call()
            .ok()
            .and_then(|r| r.into_string().ok())
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        let ctx = props["default_generation_settings"]["n_ctx"]
            .as_u64()
            .unwrap_or(8192) as usize;
        println!(
            "{model} runs after {:.0} s on {device}",
            begun.elapsed().as_secs_f32()
        );
        self.set(|s| {
            s.phase = Phase::Ready;
            s.device = device;
            s.ctx = ctx;
            s.eyes = props["modalities"]["vision"] == true;
            s.ears = props["modalities"]["audio"] == true;
        });
        Ok(())
    }

    /// where a file of one's own is put
    pub fn folder(&self) -> String {
        self.dir.display().to_string()
    }

    pub fn failed(&self, why: &str) {
        self.set(|s| s.why = why.into());
    }

    fn words(&self) -> String {
        fs::read(&self.log)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    }

    /// An engine that ends in the middle of an answer leaves only a broken line behind: what it wrote last says why.
    fn why_it_ended(&self, e: String) -> String {
        // Windows looks at a program that broke for a second or two before it is gone
        let gone = (0..12).any(|_| {
            std::thread::sleep(Duration::from_millis(250));
            match &mut *self.child.lock().unwrap() {
                Some(c) => !matches!(c.try_wait(), Ok(None)),
                None => false, // (it was ended by us, and told why already)
            }
        });
        if gone {
            // the next start begins a new log
            let _ = fs::copy(&self.log, self.log.with_extension("gagal.log"));
            format!("{e}; mesinnya berhenti: {}", self.last_words())
        } else {
            e
        }
    }

    fn last_words(&self) -> String {
        let w = self.words();
        w.lines()
            .rev()
            .find(|l| l.contains("error") || l.contains("failed"))
            .or(w.lines().rev().find(|l| !l.trim().is_empty()))
            .unwrap_or("tidak ada keterangan")
            .chars()
            .take(200)
            .collect()
    }

    // ------------------------------------------------------------------------------------ fetching
    /// how large a file is, and its SHA-256 as Hugging Face tells it
    fn ask_size(url: &str) -> Result<(u64, String), String> {
        // the answer of the site itself, not of the store it sends to
        let a = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(30))
            .build();
        let r = a
            .head(url)
            .set("user-agent", "HomeSuite")
            .call()
            .or_else(|e| match e {
                ureq::Error::Status(c, r) if (300..400).contains(&c) => Ok(r),
                e => Err(e.to_string()),
            })?;
        let h = |n: &str| r.header(n).unwrap_or("").trim_matches('"').to_string();
        let size = h("x-linked-size")
            .parse()
            .or_else(|_| h("content-length").parse())
            .unwrap_or(0);
        let sum = h("x-linked-etag");
        Ok((size, if sum.len() == 64 { sum } else { String::new() }))
    }

    fn fetch_file(&self, url: &str, to: &Path, size: u64, sum: &str) -> Result<(), String> {
        let part = to.with_extension("part");
        let mut tries = 0;
        loop {
            let have = fs::metadata(&part).map_or(0, |m| m.len());
            if size > 0 && have == size {
                break;
            }
            let r = ureq::get(url)
                .set("user-agent", "HomeSuite")
                .set("range", &format!("bytes={have}-"))
                .set("accept-encoding", "identity")
                .timeout(Duration::from_secs(6 * 3600))
                .call();
            let r = match r {
                Ok(r) => r,
                // it was whole already
                Err(ureq::Error::Status(416, _)) => break,
                Err(e) => {
                    tries += 1;
                    if tries > 20 {
                        return Err(e.to_string());
                    }
                    self.pause(5 * tries.min(12))?;
                    continue;
                }
            };
            let anew = r.status() != 206;
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(!anew)
                .write(true)
                .truncate(anew)
                .open(&part)
                .map_err(|e| e.to_string())?;
            if anew {
                self.set(|s| s.got = s.got.saturating_sub(have));
            }
            let mut from = r.into_reader();
            let mut b = vec![0u8; 1 << 18];
            loop {
                if self.stop_fetching.load(Ordering::Relaxed) {
                    return Err("dihentikan".into());
                }
                match from.read(&mut b) {
                    Ok(0) => break,
                    Ok(n) => {
                        f.write_all(&b[..n]).map_err(|e| e.to_string())?;
                        self.set(|s| s.got += n as u64);
                        tries = 0;
                    }
                    Err(_) => break,
                }
            }
            drop(f);
            let now = fs::metadata(&part).map_or(0, |m| m.len());
            if size == 0 || now == size {
                break;
            }
            if now > size {
                let _ = fs::remove_file(&part);
                self.set(|s| s.got = s.got.saturating_sub(now));
            }
            tries += 1;
            if tries > 20 {
                return Err("sambungannya terus terputus".into());
            }
            self.pause(3)?;
        }
        if !sum.is_empty() {
            if sum_of(&part)? != sum {
                let _ = fs::remove_file(&part);
                return Err("unduhannya rusak; coba lagi".into());
            }
        }
        fs::rename(&part, to).map_err(|e| e.to_string())
    }

    fn pause(&self, seconds: u64) -> Result<(), String> {
        for _ in 0..seconds * 4 {
            if self.stop_fetching.load(Ordering::Relaxed) {
                return Err("dihentikan".into());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ok(())
    }

    pub fn stop_fetching(&self) {
        self.stop_fetching.store(true, Ordering::Relaxed);
    }

    /// brings a model onto this PC. Blocks, for minutes.
    pub fn fetch(&self, id: &str) -> Result<(), String> {
        let p = self
            .packs
            .iter()
            .find(|p| p.id == id)
            .ok_or("model ini tidak dikenal")?;
        self.stop_fetching.store(false, Ordering::Relaxed);
        let mut files = vec![];
        for (name, url, size, sum) in Engine::files_of(p) {
            let to = self.dir.join(&name);
            if to.is_file() {
                continue;
            }
            let (s, h) = if size > 0 && !sum.is_empty() {
                (size, sum.to_string())
            } else {
                Engine::ask_size(url)?
            };
            files.push((to, url, s, h));
        }
        if files.is_empty() {
            return Ok(());
        }
        let size: u64 = files.iter().map(|f| f.2).sum();
        let got: u64 = files
            .iter()
            .map(|f| fs::metadata(f.0.with_extension("part")).map_or(0, |m| m.len()))
            .sum();
        let was = self.state();
        let no = match (crate::util::free_disk(&self.dir), crate::util::memory()) {
            // room for Windows itself is left
            (Some(free), _) if free < size.saturating_sub(got) + 3_000_000_000 => Some(format!(
                "disk tinggal {}, padahal perlu {} ditambah ruang kosong",
                gb(free),
                gb(size - got)
            )),
            (_, Some(ram)) if p.ram > 0 && ram < u64::from(p.ram) * 900_000_000 => Some(format!(
                "RAM laptop ini {}, padahal model ini perlu {} GB",
                gb(ram),
                p.ram
            )),
            _ => None,
        };
        if let Some(why) = no {
            self.set(|s| s.why = why.clone());
            return Err(why);
        }
        self.set(|s| {
            s.phase = Phase::Fetching;
            s.model = id.into();
            s.size = size;
            s.got = got;
            s.why.clear();
        });
        println!("fetching {id}: {} MB", size >> 20);
        for (to, url, size, sum) in files {
            if let Err(e) = self.fetch_file(url, &to, size, &sum) {
                self.set(|s| {
                    // one that ran before still does
                    s.phase = if was.phase == Phase::Ready {
                        Phase::Ready
                    } else {
                        Phase::Failed
                    };
                    s.model = if was.phase == Phase::Ready {
                        was.model.clone()
                    } else {
                        id.into()
                    };
                    s.why = e.clone();
                });
                return Err(e);
            }
        }
        if id == "pendengaran-besar" {
            let _ = fs::remove_file(self.dir.join("Qwen3-ASR-1.7B-Q8_0.gguf"));
            let _ = fs::remove_file(self.dir.join("Qwen3-ASR-1.7B-Q8_0.part"));
        }
        self.set(|s| {
            s.phase = was.phase;
            s.model = was.model;
        });
        Ok(())
    }

    /// the files of a model as they lie here: name, bytes, SHA-256 (for the trial)
    pub fn sums(&self, id: &str) -> Vec<(String, u64, String)> {
        let Some(p) = self.packs.iter().find(|p| p.id == id) else {
            return vec![];
        };
        Engine::files_of(p)
            .into_iter()
            .filter_map(|f| {
                let to = self.dir.join(&f.0);
                let sum = sum_of(&to).ok()?;
                Some((
                    f.1.to_string(),
                    fs::metadata(&to).map_or(0, |m| m.len()),
                    sum,
                ))
            })
            .collect()
    }

    pub fn forget(&self, id: &str) {
        if self.state().model == id {
            self.stop();
            self.set(|s| {
                s.phase = Phase::None;
                s.model.clear();
            });
        }
        let files: Vec<PathBuf> = match self.packs.iter().find(|p| p.id == id) {
            Some(p) => Engine::files_of(p).into_iter().map(|f| f.0).collect(),
            None => return, // a file of the person's own stays where they put it
        };
        for f in files {
            let _ = fs::remove_file(self.dir.join(&f));
            let _ = fs::remove_file(self.dir.join(&f).with_extension("part"));
        }
        if id == "pendengaran-besar" {
            let _ = fs::remove_file(self.dir.join("Qwen3-ASR-1.7B-Q8_0.gguf"));
            let _ = fs::remove_file(self.dir.join("Qwen3-ASR-1.7B-Q8_0.part"));
        }
    }

    /// how fast it writes here; with its helper and without, if it has one
    pub fn measure(&self, id: &str) -> Result<f64, String> {
        // from the start, as if it ran here for the first time
        self.stop();
        self.set(|s| {
            for l in [
                &mut s.alone,
                &mut s.two,
                &mut s.again,
                &mut s.eight,
                &mut s.cuda,
            ] {
                l.retain(|a| a != id);
            }
            s.draft.remove(id);
            s.tight.remove(id);
        });
        let mut speed = self.measured(id)?;
        let helped = self.packs.iter().find(|p| p.id == id).is_some_and(|p| {
            let mut l = Engine::files_of(p).into_iter();
            l.any(|f| name_of(&f.0).starts_with("mtp-") && self.dir.join(&f.0).is_file())
        });
        if helped {
            self.set(|s| s.alone.push(id.into()));
            self.stop();
            match self.measured(id) {
                Ok(s) if s > speed => speed = s,
                // the helper does help
                _ => {
                    self.set(|s| s.alone.retain(|a| a != id));
                    self.stop();
                }
            }
        }
        if self.on_card() {
            speed = self.tune(id, speed)?;
        }
        if self.on_card() {
            let helped = helped && !self.state().alone.iter().any(|a| a == id);
            speed = self.quicker(id, speed, helped)?;
        }
        self.set(|s| {
            s.speeds.insert(id.into(), (speed * 10.0).round() / 10.0);
        });
        self.note();
        Ok(speed)
    }

    /// tries a model that the person picked; questions that come meanwhile are told so
    pub fn try_out(&self, id: &str) -> Result<f64, String> {
        self.trying.store(true, Ordering::SeqCst);
        let r = self.measure(id);
        self.trying.store(false, Ordering::SeqCst);
        r
    }

    /// Tries the engine for older NVIDIA cards (where fetched), 8-bit KV (Nemotron only), and 2..=4 guessed MTP words
    /// at a time, each on top of what was best so far, and keeps what answers sooner. What was fetched and helps no model
    /// goes from the disk again.
    fn quicker(&self, id: &str, speed: f64, helped: bool) -> Result<f64, String> {
        let mut best = (speed, self.state().reads);
        let say = |what: &str, r: (f64, f64)| {
            format!("{what}: menulis {:.1}, membaca {:.0} token/detik", r.0, r.1).replace('.', ",")
        };
        let mut trials = vec![say("Vulkan", best)];
        let cuda = self.cuda().filter(|_| self.cuda_exe().is_some());
        // it was slower, and not only kept from running by an old driver: not offered again
        let mut tried = false;
        let run_one = || {
            let one = self.turn.lock().unwrap();
            let r = self.start_on(id, true);
            drop(one);
            r.and_then(|_| self.measured_once(id))
                .and_then(|r| self.right_mind().map(|_| r))
                .map_err(|e| self.why_it_ended(e))
        };
        // 1. CUDA first: subsequent trials run on whichever backend won
        if cuda.is_some() {
            let old_way = self.state().ways.get(id).cloned();
            self.set(|s| {
                s.cuda.retain(|a| a != id);
                s.cuda.push(id.into());
            });
            let r = run_one();
            tried |= r.is_ok();
            let r = match r {
                Ok(r) if self.ways_for(id).len() >= 2 => {
                    Ok(self.tune_cuda(id, r, &mut |t| trials.push(t)))
                }
                Ok(r) => Ok(self.tighter(id, r, helped, &mut |t| trials.push(t))),
                r => r,
            };
            match r {
                Ok(r) if waits(r.0, r.1) < waits(best.0, best.1) => {
                    trials.push(say("CUDA", r) + ", dipakai");
                    best = r;
                }
                Ok(r) => {
                    trials.push(say("CUDA", r) + ", tidak lebih cepat");
                    self.set(|s| {
                        s.cuda.retain(|a| a != id);
                        s.tight.remove(id);
                        match &old_way {
                            Some(w) => {
                                s.ways.insert(id.into(), w.clone());
                            }
                            None => {
                                s.ways.remove(id);
                            }
                        }
                    });
                }
                Err(e) => {
                    trials.push(format!("CUDA: tidak jalan di sini ({e})"));
                    self.set(|s| {
                        s.cuda.retain(|a| a != id);
                        s.tight.remove(id);
                        match &old_way {
                            Some(w) => {
                                s.ways.insert(id.into(), w.clone());
                            }
                            None => {
                                s.ways.remove(id);
                            }
                        }
                    });
                }
            }
        }
        // 2. 8-bit KV cache before MTP stepping so VRAM is freed first on 4 GB cards.
        // Gemma used its tools worse with 8-bit KV (31 December 2026: 28 and 25 of 32, else 30 and 31), Nemotron did not.
        if id.contains("nemotron") {
            self.set(|s| {
                s.eight.retain(|a| a != id);
                s.eight.push(id.into());
            });
            match run_one() {
                // (a little that is lost in 8 bits has to be worth it)
                Ok(r) if waits(r.0, r.1) * 1.05 < waits(best.0, best.1) => {
                    trials.push(say("Ingatan 8 bit", r) + ", dipakai");
                    best = r;
                }
                Ok(r) => {
                    trials.push(say("Ingatan 8 bit", r) + ", tidak lebih cepat");
                    self.set(|s| s.eight.retain(|a| a != id));
                }
                Err(e) => {
                    trials.push(format!("Ingatan 8 bit: tidak jalan di sini ({e})"));
                    self.set(|s| s.eight.retain(|a| a != id));
                }
            }
        }
        // 3. Step external MTP draft length (2..=4); stop as soon as deeper drafting does not shorten waits()
        if helped && self.state().tight.get(id).copied().unwrap_or(0) & NO_HELPER == 0 {
            let mut best_draft = 1u8;
            for n in 2u8..=4 {
                let what = format!("Tebakan {n} kata");
                self.set(|s| {
                    s.draft.insert(id.into(), n);
                });
                match run_one() {
                    Ok(r) if waits(r.0, r.1) < waits(best.0, best.1) => {
                        trials.push(say(&what, r) + ", dipakai");
                        best = r;
                        best_draft = n;
                    }
                    Ok(r) => {
                        trials.push(say(&what, r) + ", tidak lebih cepat");
                        self.set(|s| {
                            if best_draft > 1 {
                                s.draft.insert(id.into(), best_draft);
                            } else {
                                s.draft.remove(id);
                            }
                        });
                        break;
                    }
                    Err(e) => {
                        trials.push(format!("{what}: tidak jalan di sini ({e})"));
                        self.set(|s| {
                            if best_draft > 1 {
                                s.draft.insert(id.into(), best_draft);
                            } else {
                                s.draft.remove(id);
                            }
                        });
                        break;
                    }
                }
            }
        }
        self.stop();
        // (last: whether it pays hangs on how fast the engine that was kept reads)
        trials.extend(self.from_text(id, best.0));
        for t in &trials {
            println!("{id}: {t}");
        }
        self.set(|s| {
            s.trials = trials;
            s.reads = best.1.round();
            s.phase = Phase::Loading;
            if let Some(c) = cuda.as_ref().filter(|_| tried) {
                s.cuda_tried = c.mark();
            }
        });
        if cuda.is_some() && self.state().cuda.is_empty() {
            let _ = fs::remove_dir_all(self.cuda_dir());
        }
        self.note();
        self.run(id)?;
        Ok(best.0)
    }

    /// With CUDA on a mixture of experts, tries the other ways (`WAYS`) on top of the current one so MoE caching
    /// and built-in MTP are picked specifically for CUDA's memory and prefill speed.
    fn tune_cuda(
        &self,
        id: &str,
        mut r: (f64, f64),
        tell: &mut dyn FnMut(String),
    ) -> (f64, f64) {
        let ways = self.ways_for(id);
        if ways.len() < 2 {
            return r;
        }
        let file = self.main_file(id).unwrap_or_default();
        let now = self.way_of(id, &file);
        let mut best_way = now;
        for w in ways.into_iter().filter(|w| *w != now) {
            self.set(|s| {
                s.ways.insert(id.into(), w.id.into());
            });
            let one = self.turn.lock().unwrap();
            let n = self.start_on(id, true);
            drop(one);
            let n = n
                .and_then(|_| self.measured_once(id))
                .and_then(|n| self.right_mind().map(|_| n))
                .map_err(|e| self.why_it_ended(e));
            let good = matches!(n, Ok(n) if waits(n.0, n.1) < waits(r.0, r.1));
            tell(match &n {
                Ok(n) => format!(
                    "CUDA ({}): menulis {:.1}, membaca {:.0} token/detik{}",
                    w.id,
                    n.0,
                    n.1,
                    if good { "" } else { ", tidak lebih cepat" }
                )
                .replace('.', ","),
                Err(e) => format!("CUDA ({}): tidak jalan di sini ({e})", w.id),
            });
            match n {
                Ok(n) if good => {
                    r = n;
                    best_way = w;
                }
                _ => self.set(|s| {
                    s.ways.insert(id.into(), best_way.id.into());
                }),
            }
        }
        r
    }

    /// With CUDA, a model that hardly fits goes without one thing after the other, for as long as it answers sooner for
    /// it. `r`: how fast it writes and reads so far. What it came to.
    fn tighter(
        &self,
        id: &str,
        mut r: (f64, f64),
        helped: bool,
        tell: &mut dyn FnMut(String),
    ) -> (f64, f64) {
        let room = self.room();
        let takes = self.packs.iter().find(|p| p.id == id).map_or(0, |p| p.card);
        if room >= SMALL || takes == 0 || takes + 1100 < room {
            return r;
        }
        for (what, name) in TIGHT {
            if what == NO_HELPER && !helped || what == LESS_FREE && self.state().spare {
                continue;
            }
            let was = self.state().tight.get(id).copied().unwrap_or(0);
            self.set(|s| {
                s.tight.insert(id.into(), was | what);
            });
            let one = self.turn.lock().unwrap();
            let n = self.start_on(id, true);
            drop(one);
            let n = n
                .and_then(|_| self.measured_once(id))
                .and_then(|n| self.right_mind().map(|_| n))
                .map_err(|e| self.why_it_ended(e));
            // (a shorter talk has to be worth it)
            let cost = if what == SHORTER { 1.15 } else { 1.03 };
            let good = matches!(n, Ok(n) if waits(n.0, n.1) * cost < waits(r.0, r.1));
            tell(match &n {
                Ok(n) => format!(
                    "{name}: menulis {:.1}, membaca {:.0} token/detik{}",
                    n.0,
                    n.1,
                    if good { "" } else { ", tidak lebih cepat" }
                )
                .replace('.', ","),
                Err(e) => format!("{name}: tidak jalan di sini ({e})"),
            });
            match n {
                Ok(n) if good => r = n,
                _ => self.set(|s| {
                    s.tight.insert(id.into(), was);
                }),
            }
        }
        r
    }

    /// Guessing from the text itself: kept where a text that is repeated comes clearly sooner, and an ordinary answer no
    /// later. `speed`: of the ordinary answer without it.
    fn from_text(&self, id: &str, speed: f64) -> Option<String> {
        self.run(id).ok()?;
        let before = self.repeated().ok()?;
        self.set(|s| s.again.push(id.into()));
        let one = self.turn.lock().unwrap();
        let r = self.start_on(id, true);
        drop(one);
        let r = r
            .and_then(|_| self.measured_once(id))
            .and_then(|r| self.repeated().map(|q| (r.0, q)))
            .map_err(|e| self.why_it_ended(e));
        let good = matches!(r, Ok((s, q)) if s >= speed * 0.97 && q >= before * 1.15);
        if !good {
            self.set(|s| s.again.retain(|a| a != id));
        }
        self.stop();
        Some(match r {
            Ok((_, q)) => format!(
                "Tebakan dari teks: mengulang teks {before:.1} menjadi {q:.1} token/detik, {}",
                if good { "dipakai" } else { "tidak dipakai" }
            )
            .replace('.', ","),
            Err(e) => format!("Tebakan dari teks: tidak jalan di sini ({e})"),
        })
    }

    /// how fast it writes what stands there already
    fn repeated(&self) -> Result<f64, String> {
        let text = "Rapat dengan Pak Andi dari CV Jaya Abadi hari Selasa jam 10 pagi di kantor Bandung, membahas penawaran harga dan jadwal pengiriman 40 kursi. Bu Rina membawa contoh kain, dan Dedy menyiapkan surat jalan serta nomor telepon sopir.";
        let r = llm::ask(
            &self.mind(),
            json!({"messages": [{"role": "user", "content": format!("Salin teks ini dua kali, persis sama, tanpa tambahan apa pun:\n\n{text}")}],
                   "max_tokens": 160, "temperature": 0, "chat_template_kwargs": {"enable_thinking": false}}),
            &AtomicBool::new(false),
            &mut |_| {},
        )?;
        Ok(r.speed)
    }

    /// A card that works something out wrongly still writes quickly: two questions with one right answer.
    fn right_mind(&self) -> Result<(), String> {
        let mind = self.mind();
        for (ask, answer) in [
            ("Berapa 17 + 25? Tulis angkanya saja.", "42"),
            ("Apa nama ibu kota Jepang? Tulis satu kata saja.", "tokyo"),
        ] {
            let r = llm::ask(
                &mind,
                json!({"messages": [{"role": "user", "content": ask}], "max_tokens": 30, "temperature": 0,
                       "chat_template_kwargs": {"enable_thinking": false}}),
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            if !r.text.to_lowercase().contains(answer) {
                return Err("jawabannya salah hitung".into());
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------------ older NVIDIA cards
    /// where to get the engine for them, if this PC has such a card
    fn cuda(&self) -> Option<Cuda> {
        if std::ptr::eq(self.packs, EARS) || !self.on_card() || !cuda_card(&self.state().card) {
            return None;
        }
        let mut c: Cuda =
            serde_json::from_slice(&fs::read(self.exe.with_file_name("cuda.json")).ok()?).ok()?;
        c.engine.url = c.engine.url.replace("{versi}", crate::util::VERSION);
        Some(c)
    }

    fn cuda_dir(&self) -> PathBuf {
        self.dir.join("cuda")
    }

    /// the engine for older cards, if it is here and of the same version as the usual one
    fn cuda_exe(&self) -> Option<PathBuf> {
        let c = self.cuda()?;
        let v = fs::read_to_string(self.cuda_dir().join("versi.txt")).ok()?;
        let exe = self.cuda_dir().join(self.exe.file_name()?);
        (v == c.version && exe.is_file()).then_some(exe)
    }

    /// NVIDIA's files are here
    fn cuda_runtime(&self, c: &Cuda) -> bool {
        fs::read_to_string(self.cuda_dir().join("nvidia.txt")).is_ok_and(|s| s == c.runtime.sum)
    }

    /// For the page: how much has to be fetched to try the engine for older cards. Nothing: no such card, it is used
    /// already, or this version of it was tried and was slower.
    pub fn cuda_offer(&self) -> Option<u64> {
        // (whether there is a card is only asked once a model runs)
        self.state().room?;
        let c = self.cuda()?;
        if self.cuda_exe().is_some() || self.state().cuda_tried == c.mark() {
            return None;
        }
        let runtime = if self.cuda_runtime(&c) {
            0
        } else {
            c.runtime.size
        };
        Some(c.engine.size + runtime)
    }

    /// Brings the engine for older cards onto this PC. Blocks, for minutes.
    pub fn fetch_cuda(&self) -> Result<(), String> {
        let c = self.cuda().ok_or("kartu grafis ini tidak memerlukannya")?;
        let to = self.cuda_dir();
        fs::create_dir_all(&to).map_err(|e| e.to_string())?;
        // unpacked it takes more room than what is fetched
        if crate::util::free_disk(&self.dir).is_some_and(|f| f < 4_500_000_000) {
            return Err("disk hampir penuh: perlu sekitar 1,5 GB ditambah ruang kosong".into());
        }
        let mut l = vec![];
        if !self.cuda_runtime(&c) {
            l.push((&c.runtime, "nvidia.zip"));
        }
        l.push((&c.engine, "mesin.zip"));
        self.stop_fetching.store(false, Ordering::Relaxed);
        self.stop();
        let was = self.state();
        self.set(|s| {
            s.phase = Phase::Fetching;
            s.size = l.iter().map(|p| p.0.size).sum();
            s.got = l
                .iter()
                .map(|p| fs::metadata(to.join(p.1).with_extension("part")).map_or(0, |m| m.len()))
                .sum();
            s.why.clear();
        });
        let r = (|| {
            for (p, name) in &l {
                let zip = to.join(name);
                self.fetch_file(&p.url, &zip, p.size, &p.sum)?;
                unpack(&zip, &to)?;
                let _ = fs::remove_file(&zip);
                if *name == "nvidia.zip" {
                    fs::write(to.join("nvidia.txt"), &c.runtime.sum).map_err(|e| e.to_string())?;
                }
            }
            // the engine itself is the one that is here, without the part for Vulkan
            let from = self.exe.parent().unwrap_or(Path::new("."));
            for e in fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if e.path().is_file() && !n.contains("vulkan") && n != "cuda.json" {
                    fs::copy(e.path(), to.join(e.file_name())).map_err(|e| e.to_string())?;
                }
            }
            fs::write(to.join("versi.txt"), &c.version).map_err(|e| e.to_string())
        })();
        self.set(|s| {
            // it was stopped for this, and starts again with the next question
            s.phase = if was.phase == Phase::Ready {
                Phase::None
            } else {
                was.phase
            };
        });
        r
    }

    /// back to Vulkan for this model. false: it ran there already
    fn without_cuda(&self, id: &str, why: &str) -> bool {
        if self.cuda_exe().is_none() || !self.state().cuda.iter().any(|m| m == id) {
            return false;
        }
        println!("{id} runs with Vulkan again: {why}");
        self.set(|s| s.cuda.retain(|m| m != id));
        self.note();
        true
    }

    /// Tries the other ways to run a mixture of experts, and stays with the one that answers soonest. `speed`: of the one
    /// that it runs in now.
    fn tune(&self, id: &str, speed: f64) -> Result<f64, String> {
        let ways = self.ways_for(id);
        if ways.len() < 2 {
            return Ok(speed);
        }
        let file = self.main_file(id).unwrap_or_default();
        let now = self.way_of(id, &file);
        let mut best = (now, speed, self.state().reads);
        println!("{id} as \"{}\": {speed:.1}, reads {:.0}", now.id, best.2);
        for w in ways.into_iter().filter(|w| *w != now) {
            self.stop();
            self.set(|s| {
                s.ways.insert(id.into(), w.id.into());
            });
            let _one = self.turn.lock().unwrap();
            let r = self.start_on(id, true);
            drop(_one);
            let r = r.and_then(|_| self.measured_once(id));
            match r {
                Ok((s, reads)) => {
                    println!("{id} as \"{}\": {s:.1}, reads {reads:.0}", w.id);
                    if waits(s, reads) < waits(best.1, best.2) {
                        best = (w, s, reads);
                    }
                }
                Err(e) => println!("{id} as \"{}\": {e}", w.id),
            }
        }
        self.stop();
        self.set(|s| {
            s.ways.insert(id.into(), best.0.id.into());
            s.reads = best.2;
            s.phase = Phase::Loading;
        });
        self.note();
        self.run(id)?;
        Ok(best.1)
    }

    fn measured(&self, id: &str) -> Result<f64, String> {
        let mind = self.run(id)?;
        match self.asked_twice(&mind) {
            Err(e) if self.on_card() => {
                // it starts there, but does not get through
                self.stop();
                if !self.leave_more() {
                    self.without_card(&e);
                }
                self.measured(id)
            }
            r => {
                let (speed, reading) = r?;
                println!("{id}: {speed:.1} tokens a second, reads {reading:.0}");
                self.read_at(reading);
                Ok(speed)
            }
        }
    }

    /// the same, of what runs right now, and nothing is changed where it does not get through
    fn measured_once(&self, id: &str) -> Result<(f64, f64), String> {
        let mind = self.mind();
        self.asked_twice(&mind).map_err(|e| format!("{id}: {e}"))
    }

    fn asked_twice(&self, mind: &Mind) -> Result<(f64, f64), String> {
        self.set(|s| s.phase = Phase::Measuring);
        // (a tiny model, as in the trials, takes less at once)
        let ctx = self.state().ctx;
        let rules = super::read::ask(&super::trial::sample())[0]["content"].clone();
        let rules = if ctx < 4096 {
            json!(super::docs::cut(rules.as_str().unwrap_or(""), ctx / 2))
        } else {
            rules
        };
        let ask = |most: u32| {
            llm::ask(
                mind,
                json!({"messages": [
                    {"role": "system", "content": rules},
                    {"role": "user", "content": "Ceritakan dengan rinci cara menyiapkan rapat dengan klien, dari undangan sampai tindak lanjut."}],
                    "max_tokens": most, "ignore_eos": true, "temperature": 0.5, "chat_template_kwargs": {"enable_thinking": false}}),
                &AtomicBool::new(false),
                &mut |_| {},
            )
        };
        // the first time some of it is still being put together (shaders)
        let r = ask(24).and_then(|a| ask(160).map(|b| (a.reading, b)));
        self.set(|s| s.phase = Phase::Ready);
        r.map(|(reading, r)| (r.speed, reading))
    }

    /// the first of its models that is on the disk
    pub fn first_here(&self) -> Option<String> {
        self.packs
            .iter()
            .find(|p| self.there() && self.has(p.id))
            .map(|p| p.id.to_string())
    }

    /// The words in a sound (WAV, up to two minutes). `lang`: "id", or nothing if it is to find out. Blocks.
    pub fn hear(&self, model: &str, wav: &[u8], lang: &str) -> Result<String, String> {
        let mind = self.ready(model)?;
        let mark = format!("hs{}", random_token(16));
        let mut b: Vec<u8> = vec![];
        for (k, v) in [
            ("model", mind.model.as_str()),
            ("response_format", "json"),
            ("language", lang),
        ] {
            if v.is_empty() {
                continue;
            }
            b.extend(
                format!("--{mark}\r\ncontent-disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                    .as_bytes(),
            );
        }
        b.extend(format!("--{mark}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\ncontent-type: audio/wav\r\n\r\n").as_bytes());
        b.extend_from_slice(wav);
        b.extend(format!("\r\n--{mark}--\r\n").as_bytes());
        let r = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(600))
            .try_proxy_from_env(false)
            .build()
            .post(&format!("{}/audio/transcriptions", mind.url))
            .set("authorization", &format!("Bearer {}", mind.key))
            .set(
                "content-type",
                &format!("multipart/form-data; boundary={mark}"),
            )
            .send_bytes(&b);
        let t = match r {
            Ok(r) => r.into_string().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(c, r)) => {
                return Err(format!(
                    "{c} {}",
                    r.into_string()
                        .unwrap_or_default()
                        .chars()
                        .take(200)
                        .collect::<String>()
                ))
            }
            Err(e) => return Err(e.to_string()),
        };
        let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
        Ok(v["text"].as_str().unwrap_or("").trim().to_string())
    }

    /// the memory of the graphics card (MB), without what the screen and others need; 0 without a card
    pub fn room(&self) -> u32 {
        if let Some(r) = self.state().room {
            return r;
        }
        let r = self.ask_room();
        self.set(|s| s.room = Some(r));
        r
    }

    fn ask_room(&self) -> u32 {
        let out = hidden_command(&self.exe)
            .arg("--list-devices")
            .current_dir(self.exe.parent().unwrap_or(Path::new(".")))
            .stdin(std::process::Stdio::null())
            .output();
        let t = out.map_or(String::new(), |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        let Some((name, m)) = card_of(&t) else {
            return 0;
        };
        self.set(|s| s.card = name);
        (m - m / 12).saturating_sub(150)
    }

    /// how much is fetched before it can begin, in words
    pub fn how_much(&self) -> String {
        let room = self.room();
        let l: Vec<&Pack> = self.packs.iter().filter(|p| !p.asked).collect();
        let p = l.iter().find(|p| p.card <= room).or(l.last());
        let n: u64 = p.map_or(0, |p| p.size());
        if n == 0 {
            "beberapa GB".into()
        } else {
            format!("sekitar {}", gb(n))
        }
    }

    /// a larger one that this PC could hold, for whoever wants to try it
    pub fn larger(&self) -> Option<&'static Pack> {
        let ram = crate::util::memory()?;
        let free = crate::util::free_disk(&self.dir)?;
        self.packs.iter().find(|p| {
            p.asked
                && !self.has(p.id)
                && ram >= u64::from(p.ram) * 900_000_000
                && free >= p.size() + 15_000_000_000
        })
    }

    /// how fast a model is here, fetched and tried if that is not known
    fn speed_of(&self, p: &Pack, on: &dyn Fn(String)) -> Result<f64, String> {
        if let Some(s) = self.state().speeds.get(p.id).copied() {
            if self.has(p.id) || s < fast() {
                return Ok(s);
            }
        }
        if !self.has(p.id) {
            on(format!("Mengunduh {}…", p.name));
            self.fetch(p.id)?;
        }
        on(format!("Mencoba {} di laptop ini…", p.name));
        self.measure(p.id)
    }

    /// Finds the model for this PC, the most capable one that is fast enough: first one that fits on the graphics card,
    /// then better ones if they would be fast enough too. `on` hears what happens. Blocks.
    pub fn choose(&self, on: &dyn Fn(String)) -> Result<String, String> {
        self.trying.store(true, Ordering::SeqCst);
        let r = self.chosen(on);
        self.trying.store(false, Ordering::SeqCst);
        r
    }

    fn chosen(&self, on: &dyn Fn(String)) -> Result<String, String> {
        // looked at anew: the driver may be another one by now
        if !self.state().no_card.is_empty() {
            self.stop();
            self.set(|s| {
                s.no_card.clear();
                s.speeds.clear();
                s.room = None;
            });
        }
        let l: Vec<&Pack> = self.packs.iter().filter(|p| !p.asked).collect();
        let room = self.room();
        let begin = l
            .iter()
            .position(|p| p.ram == 0 && p.card <= room)
            .unwrap_or(l.len().saturating_sub(1));
        println!("the graphics card has room for {room} MB");
        let mut why = "tidak ada model yang jalan di laptop ini".to_string();
        let mut best: Option<(&Pack, f64)> = None;
        for p in &l[begin..] {
            match self.speed_of(p, on) {
                Ok(s) => {
                    if best.map_or(true, |b| s > b.1) {
                        best = Some((p, s));
                    }
                    if s >= fast() {
                        break;
                    }
                    on(format!(
                        "{}: {s:.0} token per detik, terlalu lambat di sini.",
                        p.name
                    ));
                }
                // no more than it could not be fetched: the next one could not either
                Err(e) if !self.has(p.id) => {
                    why = e;
                    break;
                }
                Err(e) => {
                    on(format!("{} tidak bisa dipakai di sini: {e}", p.name));
                    why = e;
                }
            }
        }
        let Some((known, speed)) = best else {
            return Err(why);
        };
        if speed >= fast() {
            let ram = ram_speed() * 0.65;
            for p in &l[..begin] {
                let would = guess(known, speed, p, room, ram);
                println!(
                    "{} would write about {would:.0} tokens a second here (memory {ram:.0} GB/s)",
                    p.id
                );
                let tried = self.state().speeds.get(p.id).copied();
                if tried.unwrap_or(would) < fast() {
                    continue;
                }
                match self.speed_of(p, on) {
                    Ok(s) if s >= fast() => return Ok(p.id.into()),
                    Ok(s) => {
                        // too slow after all: its place on the disk is given back
                        println!("{}: only {s:.1}", p.id);
                        self.forget(p.id);
                    }
                    Err(e) => println!("{}: {e}", p.id),
                }
            }
        }
        Ok(known.id.into())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// someone waits for an answer: the reading of chats stops for them
pub struct Talking<'a>(&'a Engine);

impl Engine {
    pub fn talking(&self) -> Talking<'_> {
        self.talking.fetch_add(1, Ordering::SeqCst);
        self.reading.store(true, Ordering::SeqCst);
        Talking(self)
    }

    pub fn busy_talking(&self) -> bool {
        self.talking.load(Ordering::SeqCst) > 0
    }
}

impl Drop for Talking<'_> {
    fn drop(&mut self) {
        self.0.talking.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ways_of_a_mixture() {
        for m in [
            "Qwen4-35B-A3B-UD-IQ2_XXS-00001-of-00002.gguf",
            "gemma-4-26B-A4B-it-qat-UD-Q4_K_XL.gguf",
        ] {
            assert!(is_mixture(m), "{m}");
        }
        assert!(!is_mixture("gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf"));
        assert!(guesses("Qwen4-35B-A3B-UD-IQ2_XXS-00001-of-00002.gguf"));
        assert!(!guesses("gemma-4-26B-A4B-it-qat-UD-Q4_K_XL.gguf"));
        assert_eq!(
            way_args(&WAYS[0], false).join(" "),
            "-b 1024 -ub 1024 --spec-type draft-mtp --spec-draft-n-max 1 --spec-draft-p-min 0.5"
        );
        assert_eq!(
            way_args(&WAYS[2], true).join(" "),
            "-b 512 -ub 320 --moe-cache-fit --moe-cache-cpu-share 0.9 --spec-type draft-mtp --spec-draft-n-max 1 --spec-draft-p-min 0.5"
        );
        assert_eq!(
            way_cache_args(&WAYS[3], false).join(" "),
            "-b 1024 -ub 1024 --moe-cache-fit --moe-cache-cpu-share 0.9"
        );
        // reading counts as well: what writes a little slower and reads twice as fast wins
        assert!(waits(9.0, 200.0) < waits(10.0, 60.0));
        assert!(waits(12.0, 80.0) < waits(6.0, 90.0));
        // a GTX 980M, 31 December 2026: Gemma E4B is quicker with Vulkan, E2B with CUDA
        assert!(waits(25.9, 180.0) < waits(15.6, 700.0));
        assert!(waits(45.0, 1000.0) < waits(41.0, 300.0));
    }

    #[test]
    fn guesses_and_older_cards() {
        assert_eq!(
            spec_args(true, true, "1", false, false).join(" "),
            "--spec-type ngram-mod,draft-mtp --spec-ngram-mod-n-match 24 --spec-ngram-mod-n-min 4 --spec-ngram-mod-n-max 8 --spec-draft-n-max 1"
        );
        assert_eq!(
            spec_args(true, true, "3", true, false).join(" "),
            "--spec-type ngram-mod,draft-mtp --spec-ngram-mod-n-match 24 --spec-ngram-mod-n-min 2 --spec-ngram-mod-n-max 4 --spec-draft-n-max 3"
        );
        assert_eq!(
            spec_args(true, false, "2", true, true).join(" "),
            "--spec-type draft-mtp --spec-draft-n-max 2 --spec-draft-p-min 0.5"
        );
        assert!(spec_args(false, false, "1", false, false).is_empty());
        assert_eq!(
            (0..=5).map(draft_str).collect::<Vec<_>>(),
            ["1", "1", "2", "3", "4", "1"]
        );
        assert!(may_think_here("gemma4-e2b", 18.0, true));
        assert!(may_think_here("gemma4-e4b", 49.8, false));
        assert!(may_think_here("nemotron-bolt-e4b-q4", 35.0, false));
        assert!(!may_think_here("gemma4-e4b", 49.8, true));
        assert!(!may_think_here("gemma4-e4b", 25.0, false));
        // new Q4_0 packs have distinct local filenames and valid SHA-256 hex strings
        for id in ["gemma4-26b", "nemotron-bolt-e4b-q4"] {
            let p = PACKS.iter().find(|p| p.id == id).expect(id);
            let files = Engine::files_of(p);
            assert_eq!(files.len(), 3, "{id}");
            assert!(files.iter().any(|f| name_of(&f.0).starts_with("mmproj-")));
            assert!(files.iter().any(|f| name_of(&f.0).starts_with("mtp-")));
            assert!(files.iter().all(|f| f.2 > 0 && f.3.len() == 64));
        }
        // legacy Qwen3-ASR Q8_0 left in data\asisten\model never shows up as a user chat model
        let d = std::env::temp_dir().join(format!("hs-asr-own-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("Qwen3-ASR-1.7B-Q8_0.gguf"), "GGUF").unwrap();
        let e = Engine::new(PACKS, d.join("x"), d.clone(), d.join("log"), 1);
        assert!(e.own().is_empty());
        let _ = fs::remove_dir_all(&d);
        for n in [
            "NVIDIA GeForce GTX 980M",
            "NVIDIA GeForce GTX 970",
            "Quadro M4000",
        ] {
            assert!(cuda_card(n), "{n}");
        }
        for n in [
            "NVIDIA GeForce GTX 960M",
            "NVIDIA GeForce GTX 1060",
            "NVIDIA GeForce RTX 3060",
            "NVIDIA GeForce GTX 750 Ti",
            "AMD Radeon RX 580",
        ] {
            assert!(!cuda_card(n), "{n}");
        }
    }

    /// the whole way with small files in place of the large ones: fetched, unpacked, used, and given up again
    #[test]
    fn engine_for_older_cards() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("hs-cuda-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("bin")).unwrap();
        for n in ["llama-server", "ggml-vulkan.dll", "llama.dll"] {
            fs::write(d.join("bin").join(n), n).unwrap();
        }
        let zipped = |file: &str| {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
            z.start_file(file, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(file.as_bytes()).unwrap();
            z.finish().unwrap().into_inner()
        };
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let (a, b) = (zipped("ggml-cuda.dll"), zipped("cublas64_12.dll"));
        let piece = |n: &str, b: &[u8]| {
            use sha2::Digest;
            let sum: String = sha2::Sha256::digest(b)
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect();
            json!({"url": format!("{at}/{n}"), "size": b.len(), "sum": sum})
        };
        let info = json!({"version": "b1-x", "engine": piece("a", &a), "runtime": piece("b", &b)});
        fs::write(d.join("bin/cuda.json"), info.to_string()).unwrap();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut q = vec![0; 2000];
                let n = s.read(&mut q).unwrap();
                let body = if q[..n].starts_with(b"GET /a") {
                    &a
                } else {
                    &b
                };
                let _ = s.write_all(
                    format!(
                        "HTTP/1.1 206 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                );
                let _ = s.write_all(body);
            }
        });
        let e = Engine::new(
            PACKS,
            d.join("bin/llama-server"),
            d.join("models"),
            d.join("log"),
            1,
        );
        // nothing is offered before the card is known, nor for another one
        assert_eq!(e.cuda_offer(), None);
        e.set(|s| {
            s.room = Some(3500);
            s.card = "NVIDIA GeForce GTX 1060".into();
        });
        assert_eq!(e.cuda_offer(), None);
        e.set(|s| s.card = "NVIDIA GeForce GTX 980M".into());
        assert!(e.cuda_offer().is_some_and(|n| n > 200));
        e.fetch_cuda().unwrap();
        let exe = e.cuda_exe().unwrap();
        for (n, there) in [
            ("ggml-cuda.dll", true),
            ("cublas64_12.dll", true),
            ("llama.dll", true),
            ("ggml-vulkan.dll", false),
            ("cuda.json", false),
            ("nvidia.zip", false),
        ] {
            assert_eq!(exe.with_file_name(n).is_file(), there, "{n}");
        }
        assert_eq!(e.cuda_offer(), None);
        // it ends by itself: that model goes back to Vulkan
        e.set(|s| s.cuda.push("m".into()));
        assert!(e.without_cuda("m", "test") && !e.without_cuda("m", "test"));
        // another version of the engine: only the small part is fetched anew
        let mut newer = info;
        newer["version"] = json!("b2-x");
        fs::write(d.join("bin/cuda.json"), newer.to_string()).unwrap();
        assert!(e.cuda_exe().is_none());
        assert_eq!(e.cuda_offer(), newer["engine"]["size"].as_u64());
        let _ = fs::remove_dir_all(&d);
    }

    const fn pack(card: u32, reads: u32) -> Pack {
        Pack {
            id: "x",
            name: "X",
            about: "",
            card,
            reads,
            ram: 0,
            asked: false,
            files: &[],
        }
    }

    #[test]
    fn the_right_card() {
        let l = "Available devices:\n  Vulkan0: Intel(R) HD Graphics 4600 (HSW GT2) (15900 MiB, 15000 MiB free)\n  Vulkan1: NVIDIA GeForce GTX 980M (4096 MiB, 3800 MiB free)\n";
        assert_eq!(card_of(l), Some(("NVIDIA GeForce GTX 980M".into(), 4096)));
        assert_eq!(
            card_of("  Vulkan0: Intel(R) UHD Graphics 620 (7900 MiB, 7000 MiB free)"),
            Some(("Intel(R) UHD Graphics 620".into(), 7900))
        );
        assert_eq!(
            card_of("  Vulkan0: llvmpipe (LLVM 20.1.2, 256 bits) (31900 MiB, 31000 MiB free)"),
            None
        );
        assert_eq!(card_of("Available devices:\n"), None);
    }

    #[test]
    fn models_of_ones_own() {
        let d = std::env::temp_dir().join(format!("hs-model-{}", std::process::id()));
        let put = |f: &str| {
            let p = d.join("punya").join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "GGUF").unwrap();
        };
        put("mmproj saya/Qwen-7B-Q4.gguf");
        put("mmproj saya/mmproj-F16.gguf");
        put("a/b/Besar-00001-of-00002.gguf");
        put("a/b/Besar-00002-of-00002.gguf");
        put("a/catatan.txt");
        put("Dua-Q4.gguf");
        put("Tiga-Q4.gguf");
        let e = Engine::new(PACKS, d.join("x"), d.join("model"), d.join("log"), 1);
        assert!(e.own().is_empty());
        e.look_in(&d.join("punya").to_string_lossy());
        let own = e.own();
        let mut names: Vec<String> = own
            .iter()
            .map(|f| e.name_of(&format!("file:{f}")))
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["Besar-00001-of-00002", "Dua-Q4", "Qwen-7B-Q4", "Tiga-Q4"]
        );
        assert!(own.iter().all(|f| e.has(&format!("file:{f}"))));
        let eyes = |f: &str| e.eyes_of(&d.join("punya").join(f)).map(|p| name_of(&p));
        assert_eq!(
            eyes("mmproj saya/Qwen-7B-Q4.gguf").as_deref(),
            Some("mmproj-F16.gguf")
        );
        put("mmproj-dua-q4-F16.gguf");
        assert_eq!(
            eyes("Dua-Q4.gguf").as_deref(),
            Some("mmproj-dua-q4-F16.gguf")
        );
        // versions with a point, and other sizes beside them
        put("Qwen3.5-4B-UD-Q4_K_XL.gguf");
        put("Qwen3.5-9B-Q4_K_M.gguf");
        put("Qwen3.5-2B-Q4_K_M.gguf");
        put("mmproj-Qwen3.5-9B-F16.gguf");
        put("mmproj-Qwen3.5-4B-F16.gguf");
        let of = |f: &str| eyes(f);
        assert_eq!(
            of("Qwen3.5-4B-UD-Q4_K_XL.gguf").as_deref(),
            Some("mmproj-Qwen3.5-4B-F16.gguf")
        );
        assert_eq!(
            of("Qwen3.5-9B-Q4_K_M.gguf").as_deref(),
            Some("mmproj-Qwen3.5-9B-F16.gguf")
        );
        assert_eq!(of("Qwen3.5-2B-Q4_K_M.gguf"), None);
        assert_eq!(eyes("Tiga-Q4.gguf"), None);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn how_fast_another_one_would_be() {
        let small = pack(3400, 2700);
        // fits as well: only its size counts
        let g = guess(&small, 30.0, &pack(3600, 3240), 3700, 13.0);
        assert!((g - 25.0).abs() < 0.1, "{g}");
        // a gigabyte of it stays in slow memory
        let g = guess(&small, 30.0, &pack(4700, 3300), 3700, 13.0);
        assert!((9.0..11.0).contains(&g), "{g}");
        assert!(ram_speed() > 0.5);
    }
}
