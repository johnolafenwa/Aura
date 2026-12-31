//! The snapshot file: every collection with its indexes.

use hashbrown::HashMap;

use crate::bytes::{Decoder, Encoder};
use crate::collection::Collection;
use crate::column::Column;
use crate::error::{ensure, Fault, Result};
use crate::hnsw::{Hnsw, MOST_LAYERS};
use crate::ivf::Ivf;
use crate::mask::Mask;
use crate::operation::{
    decode_hnsw_options, decode_ivf_options, decode_schema, encode_hnsw_options,
    encode_ivf_options, encode_schema, small, Collections,
};
use crate::points::Points;
use crate::quantizer::Quantizer;

const OPENING: &[u8; 8] = b"VDBSNAP1";
const CLOSING: &[u8; 8] = b"VDBDONE1";

pub fn encode(epoch: u32, collections: &Collections) -> Result<Vec<u8>> {
    let mut out = Encoder::default();
    out.data.extend_from_slice(OPENING);
    out.u32(epoch);
    out.u32(collections.len() as u32);
    for (name, collection) in collections {
        let mut section = Encoder::default();
        encode_collection(name, collection, &mut section);
        out.framed(&section.data)?;
    }
    out.data.extend_from_slice(CLOSING);
    Ok(out.data)
}

/// Gives the epoch and the collections.
pub fn decode(data: &[u8]) -> Result<(u32, Collections)> {
    let mut input = Decoder::new(data);
    ensure(input.take(8)? == OPENING, Fault::Corrupt)?;
    let epoch = input.u32()?;
    let mut collections = Collections::new();
    for _ in 0..input.u32()? {
        let size = input.u32()?;
        let crc = input.u32()?;
        let body = input.take(size as usize)?;
        ensure(crc32fast::hash(body) == crc, Fault::Corrupt)?;
        let (name, collection) = decode_collection(body)?;
        ensure(
            collections.insert(name, collection).is_none(),
            Fault::Corrupt,
        )?;
    }
    ensure(input.take(8)? == CLOSING, Fault::Corrupt)?;
    input.finish()?;
    Ok((epoch, collections))
}

fn encode_collection(name: &str, collection: &Collection, out: &mut Encoder) {
    let points = &collection.points;
    out.string(name);
    encode_schema(&collection.schema, out);
    out.varint(points.len() as u64);
    out.data.extend(points.live.bytes());
    let mut before = 0;
    for id in &points.ids {
        out.zigzag(id - before);
        before = *id;
    }
    let mut row = Vec::with_capacity(collection.schema.dim);
    out.data.reserve(4 * collection.schema.dim * points.len());
    for slot in 0..points.len() as u32 {
        row.clear();
        points.rows.extend_row(slot, &mut row);
        out.vector(&row);
    }
    for column in &collection.columns {
        column.encode(out);
    }
    for is_indexed in &collection.indexed {
        out.u8(u8::from(*is_indexed));
    }

    out.u8(u8::from(collection.quantizer.is_some()));
    if let Some(quantizer) = &collection.quantizer {
        out.u32(quantizer.scale);
    }
    out.u8(u8::from(collection.ivf.is_some()));
    if let Some(ivf) = &collection.ivf {
        encode_ivf_options(ivf.options, out);
        out.varint(ivf.lists.len() as u64);
        out.vector(&ivf.centres.components);
        for list in &ivf.lists {
            out.ascending(list.iter().map(|slot| u64::from(*slot)));
        }
    }
    out.u8(u8::from(collection.hnsw.is_some()));
    if let Some(hnsw) = &collection.hnsw {
        encode_hnsw_options(hnsw.options, out);
        out.varint(u64::from(hnsw.state));
        out.varint(hnsw.entry.map_or(0, |slot| u64::from(slot) + 1));
        out.varint(hnsw.top as u64);
        for slot in 0..points.len() as u32 {
            out.varint(hnsw.height(slot) as u64);
            for layer in 0..hnsw.height(slot) {
                let links = hnsw.links(slot, layer);
                out.varint(links.len() as u64);
                for slot in links {
                    out.varint(u64::from(*slot));
                }
            }
        }
    }
}

fn decode_collection(body: &[u8]) -> Result<(String, Collection)> {
    let mut input = Decoder::new(body);
    let name = input.string()?.to_string();
    let schema = decode_schema(&mut input)?;
    let count = input.count()?;

    let mut points = Points::new(schema.metric, schema.dim);
    let live = input.bits(count)?;
    points.live = Mask::from_flags(&live);
    let mut slots = HashMap::new();
    let mut before = 0_i64;
    for (slot, is_live) in live.into_iter().enumerate() {
        before = before.checked_add(input.zigzag()?).ok_or(Fault::Corrupt)?;
        ensure(before >= 0, Fault::Corrupt)?;
        points.ids.push(before);
        if is_live {
            ensure(slots.insert(before, slot as u32).is_none(), Fault::Corrupt)?;
        }
    }
    ensure(input.remaining() / 4 / schema.dim >= count, Fault::Corrupt)?;
    points.rows.reserve(count);
    let mut row = Vec::with_capacity(schema.dim);
    for _ in 0..count {
        row.clear();
        input.vector_into(schema.dim, &mut row)?;
        points.rows.push(&row);
    }

    let columns = schema
        .fields
        .iter()
        .map(|field| Column::decode(field.kind, count, &mut input))
        .collect::<Result<Vec<_>>>()?;
    let mut collection = Collection::new(schema);
    collection.points = points;
    collection.slots = slots;
    collection.columns = columns;
    for field in 0..collection.columns.len() {
        collection.indexed[field] = input.flag()?;
    }
    let points = &collection.points;
    if input.flag()? {
        let scale = input.u32()?;
        ensure(scale > 0, Fault::Corrupt)?;
        collection.quantizer = Some(Quantizer::with_scale(&points.rows, points.len(), scale));
    }
    if input.flag()? {
        collection.ivf = Some(decode_ivf(&mut input, points)?);
    }
    if input.flag()? {
        collection.hnsw = Some(decode_hnsw(&mut input, points)?);
    }
    input.finish()?;
    Ok((name, collection))
}

fn decode_ivf(input: &mut Decoder, points: &Points) -> Result<Ivf> {
    let options = decode_ivf_options(input)?;
    let k = input.count()?;
    let mut centres = Vec::new();
    let dim = points.rows.dim;
    input.vector_into(k.checked_mul(dim).ok_or(Fault::Corrupt)?, &mut centres)?;
    let mut lists = Vec::with_capacity(k);
    let mut listed = vec![false; points.len()];
    for _ in 0..k {
        let list: Vec<u32> = input
            .ascending(points.len() as u64)?
            .into_iter()
            .map(|slot| slot as u32)
            .collect();
        for slot in &list {
            ensure(!listed[*slot as usize], Fault::Corrupt)?;
            listed[*slot as usize] = true;
        }
        lists.push(list);
    }
    let all_live = listed
        .iter()
        .zip(0..)
        .all(|(l, slot)| *l == points.live.contains(slot));
    ensure(all_live, Fault::Corrupt)?;
    Ok(Ivf::from_parts(options, &points.rows, centres, lists))
}

fn decode_hnsw(input: &mut Decoder, points: &Points) -> Result<Hnsw> {
    let options = decode_hnsw_options(input)?;
    let state = small(input)?;
    let entry = input.varint()?;
    let top = input.varint()? as usize;
    let mut links = Vec::with_capacity(points.len());
    for _ in 0..points.len() {
        let layers = (0..input.count()?)
            .map(|_| {
                (0..input.count()?)
                    .map(|_| small(input))
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        links.push(layers);
    }

    // Every link leads to a node that is on the same layer.
    let layers_of = |slot: u32| links.get(slot as usize).map_or(0, Vec::len);
    for layers in &links {
        for (layer, slots) in layers.iter().enumerate() {
            ensure(slots.len() <= options.limit(layer), Fault::Corrupt)?;
            ensure(
                slots.iter().all(|slot| layers_of(*slot) > layer),
                Fault::Corrupt,
            )?;
        }
    }
    let highest = links.iter().map(Vec::len).max().unwrap_or(0);
    ensure(highest <= MOST_LAYERS, Fault::Corrupt)?;
    let entry = if entry == 0 {
        ensure(highest == 0 && top == 0, Fault::Corrupt)?;
        None
    } else {
        let slot = u32::try_from(entry - 1).map_err(|_| Fault::Corrupt)?;
        ensure(
            highest == top + 1 && layers_of(slot) == highest,
            Fault::Corrupt,
        )?;
        Some(slot)
    };
    Ok(Hnsw::from_parts(options, state, entry, top, &links))
}
