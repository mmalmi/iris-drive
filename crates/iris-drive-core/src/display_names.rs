//! Display names are for recognition only. Invitations and device actions always
//! use the original identifier.

/// Ignore key-shaped names, including shortened IDs saved by older clients.
#[must_use]
pub fn readable_name(value: &str) -> Option<&str> {
    let name = value.trim();
    let lower = name.to_ascii_lowercase();
    if name.is_empty()
        || lower.contains("npub1")
        || lower.contains("nprofile1")
        || (name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return None;
    }
    Some(name)
}

/// Same word lists and hash as Iris Kit and Iris Games. Use canonical hex
/// so a pasted address and a search result for the same key agree.
#[must_use]
pub fn generated_name(key: &str) -> String {
    let normalized = crate::normalize_app_key_pubkey(key);
    let seed = normalized.as_deref().unwrap_or(key);
    let mut first = 0x811c_9dc5_u32;
    let mut second = 0x85eb_ca6b_u32;
    for byte in seed.bytes() {
        first = (first ^ u32::from(byte)).wrapping_mul(16_777_619);
        second = (second ^ u32::from(byte)).wrapping_mul(2_246_822_519);
    }
    format!(
        "{} {}",
        ADJECTIVES[first as usize % ADJECTIVES.len()],
        NOUNS[second as usize % NOUNS.len()]
    )
}

#[rustfmt::skip]
const ADJECTIVES: &[&str] = &[
    "Amber", "Analog", "Arcane", "Astral", "Aurora", "Azure", "Blissful", "Blooming",
    "Bold", "Bright", "Brilliant", "Calm", "Celestial", "Charming", "Clear", "Clever",
    "Cosmic", "Crimson", "Crystal", "Curious", "Daring", "Deep", "Dreamy", "Electric",
    "Emerald", "Ethereal", "Fabled", "Feral", "Festival", "Floating", "Fluent", "Free",
    "Friendly", "Gentle", "Glowing", "Golden", "Graceful", "Harmonic", "Hidden", "Honey",
    "Infinite", "Kind", "Laughing", "Liminal", "Lucid", "Lunar", "Lush", "Magnetic",
    "Mellow", "Mercury", "Midnight", "Mirrored", "Mystic", "Neon", "Nimble", "Noble",
    "Northern", "Nova", "Opal", "Open", "Pacific", "Patient", "Pearl", "Playful",
    "Polished", "Prismatic", "Quiet", "Radiant", "Restless", "River", "Ruby", "Saffron",
    "Secret", "Serene", "Signal", "Silver", "Solar", "Sparkling", "Spiral", "Stellar",
    "Still", "Stormy", "Sunny", "Swift", "Tender", "Verdant", "Velvet", "Vivid",
    "Warm", "Wandering", "Wild", "Wise", "Witty", "Wonder", "Zephyr",
];

#[rustfmt::skip]
const NOUNS: &[&str] = &[
    "Anchor", "Archive", "Atlas", "Aurora", "Beacon", "Bloom", "Bridge", "Canvas",
    "Cascade", "Cipher", "Circuit", "Cloud", "Comet", "Compass", "Constellation",
    "Cove", "Daydream", "Drift", "Echo", "Ember", "Field", "Festival", "Flame",
    "Flux", "Forest", "Forge", "Fountain", "Garden", "Glacier", "Halo", "Harbor",
    "Harmony", "Hearth", "Horizon", "Lantern", "Library", "Lighthouse", "Lagoon",
    "Labyrinth", "Meadow", "Melody", "Mirage", "Mosaic", "Nebula", "Nimbus", "Nova",
    "Oasis", "Opal", "Orbit", "Orchard", "Paradox", "Pearl", "Planet", "Portal",
    "Prism", "Pulse", "Quartz", "Quest", "Radiance", "Rain", "Reef", "Riddle",
    "Ripple", "River", "Sanctuary", "Satellite", "Serenade", "Signal", "Solstice",
    "Spark", "Spectrum", "Spiral", "Starlight", "Station", "Studio", "Summit",
    "Sunrise", "Tempo", "Thread", "Tide", "Trail", "Valley", "Velvet", "Voyager",
    "Vortex", "Wave", "Wonder", "Zenith",
];
