//! Embedded offline reverse geocoding (`places.json`) and trip clustering.
use dj_studio::album::{MapPin, PhotoCard, TripGroup};
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

struct PlaceEntry {
    name: String,
    lat: f64,
    lng: f64,
}

struct PlaceIndex {
    entries: Vec<PlaceEntry>,
    grid: HashMap<(i32, i32), Vec<usize>>,
}

static PLACES: LazyLock<PlaceIndex> = LazyLock::new(|| {
    let raw: Vec<(String, f64, f64)> =
        serde_json::from_str(include_str!("../assets/places.json")).unwrap_or_default();
    let mut entries = Vec::with_capacity(raw.len());
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (name, lat, lng) in raw {
        let idx = entries.len();
        let cell = (lat.floor() as i32, lng.floor() as i32);
        grid.entry(cell).or_default().push(idx);
        entries.push(PlaceEntry { name, lat, lng });
    }
    PlaceIndex { entries, grid }
});

pub fn haversine_km(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let r = 6371.0;
    let dlat = (lat2 - lat1).to_radians();
    let dlng = (lng2 - lng1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlng / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().min(1.0).asin()
}

pub fn nearest_place(lat: f64, lng: f64) -> Option<String> {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lng) {
        return None;
    }
    let idx = &*PLACES;
    let cy = lat.floor() as i32;
    let cx = lng.floor() as i32;
    let mut best: Option<(f64, &str)> = None;
    for dy in -1..=1 {
        for dx in -1..=1 {
            if let Some(bucket) = idx.grid.get(&(cy + dy, cx + dx)) {
                for &i in bucket {
                    let e = &idx.entries[i];
                    let d = haversine_km(lat, lng, e.lat, e.lng);
                    if d <= 80.0 && best.map_or(true, |(bd, _)| d < bd) {
                        best = Some((d, e.name.as_str()));
                    }
                }
            }
        }
    }
    best.map(|(_, name)| name.to_string())
}

pub fn build_map_pins(rows: &[(PhotoCard, f64, f64)]) -> Vec<MapPin> {
    let mut grouped: BTreeMap<String, MapPin> = BTreeMap::new();
    for (card, lat, lng) in rows {
        let place = if card.place_name.is_empty() {
            nearest_place(*lat, *lng).unwrap_or_else(|| format!("{lat:.2}, {lng:.2}"))
        } else {
            card.place_name.clone()
        };
        let entry = grouped.entry(place.clone()).or_insert_with(|| MapPin {
            place_name: place,
            cover_photo_id: Some(card.id),
            ..Default::default()
        });
        entry.lat = (entry.lat * entry.count as f64 + lat) / (entry.count + 1) as f64;
        entry.lng = (entry.lng * entry.count as f64 + lng) / (entry.count + 1) as f64;
        entry.count += 1;
        entry.photo_ids.push(card.id);
        entry
            .points
            .push((card.id, *lat, *lng, card.file_name.clone()));
    }
    let mut pins: Vec<_> = grouped.into_values().collect();
    pins.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.place_name.cmp(&b.place_name))
    });
    pins
}

pub fn group_trips(rows: &[(PhotoCard, f64, f64)]) -> Vec<TripGroup> {
    let mut sorted: Vec<&(PhotoCard, f64, f64)> = rows.iter().collect();
    sorted.sort_by_key(|(c, _, _)| c.taken_at);
    let mut trips = Vec::new();
    let mut current: Vec<&(PhotoCard, f64, f64)> = Vec::new();

    let flush = |group: &[&(PhotoCard, f64, f64)], trips: &mut Vec<TripGroup>| {
        if group.len() < 2 {
            return;
        }
        let first = group.first().unwrap();
        let last = group.last().unwrap();
        let avg_lat = group.iter().map(|(_, lat, _)| *lat).sum::<f64>() / group.len() as f64;
        let avg_lng = group.iter().map(|(_, _, lng)| *lng).sum::<f64>() / group.len() as f64;
        let place_name = group
            .iter()
            .find_map(|(c, lat, lng)| {
                if !c.place_name.is_empty() {
                    Some(c.place_name.clone())
                } else {
                    nearest_place(*lat, *lng)
                }
            })
            .unwrap_or_else(|| "周边探索".into());
        let trip_id = (trips.len() as i64) + 1;
        let title = if first.0.date_day == last.0.date_day {
            format!("{place_name} · {}", first.0.date_day)
        } else {
            format!("{place_name} ({} ~ {})", first.0.date_day, last.0.date_day)
        };
        trips.push(TripGroup {
            trip_id,
            title,
            place_name,
            start_day: first.0.date_day.clone(),
            end_day: last.0.date_day.clone(),
            count: group.len(),
            lat: avg_lat,
            lng: avg_lng,
            cover_photo_id: Some(first.0.id),
            photo_ids: group.iter().map(|(c, _, _)| c.id).collect(),
        });
    };

    for item in sorted {
        if let Some(prev) = current.last().copied() {
            let dt = (item.0.taken_at - prev.0.taken_at).abs();
            let dist = haversine_km(prev.1, prev.2, item.1, item.2);
            if dt <= 48 * 3600 && dist <= 120.0 {
                current.push(item);
                continue;
            }
        }
        flush(&current, &mut trips);
        current.clear();
        current.push(item);
    }
    flush(&current, &mut trips);
    trips.reverse();
    trips
}
