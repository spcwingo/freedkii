//! Reader for the `.kmf` meshes in `Meshes.WAD`.
//!
//! # Provenance
//!
//! Every mesh blob in the retail `Meshes.WAD` is stored with the WAD's
//! byte-oriented compressor. The compressed form starts with `0x10 0xFB`, a
//! three-byte big-endian decompressed size, and a token stream:
//!
//! ```text
//! +0x00  10 FB
//! +0x02  u24be decompressed size
//! +0x05  token stream
//! ```
//!
//! Decompressing all 1,950 blobs yields exactly the declared length, consumes
//! the whole blob, and begins with `KMSH` — that is the check the tests pin.
//!
//! The decompressed file is a chunk tree, all little-endian:
//!
//! ```text
//! KMSH  u32 size, u32 version (17)
//! HEAD  u32 size, u32 kind (1 mesh, 2 anim, 3 group), u32 one
//! MATL  u32 size, u32 count, count * MAT2
//! MAT2  u32 size, cstr name, u32 texture count, count * cstr texture,
//!       u32 flags, f32 emissive, f32 specular, cstr environment map
//! MESH  u32 size
//!   HEAD  u32 size, cstr name, u32 sprite count, u32 geometry count,
//!         f32 x, y, z, f32 scale, u32 LOD count
//!   CTRL  u32 size, u32 count, count * (u32, u32)
//!   SPRS  u32 size
//!     sprite count * SPHD  u32 size, LOD count * u32 face count,
//!                          u32 vertex count, f32 mm factor
//!     sprite count * SPRS  u32 size, u32 material,
//!                          per LOD: face count * 3 bytes (vertex indices),
//!                          vertex count * (u16 geom index, u16 u, u16 v,
//!                          f32 nx, ny, nz)
//!   GEOM  u32 size, geometry count * (f32 x, y, z)
//! ANIM  u32 size
//!   HEAD  u32 size, cstr name, u32 sprite count, u32 frame count,
//!         u32 index count, u32 geometry count, u32 frame factor function,
//!         f32 x, y, z, f32 cube scale, f32 scale, u32 LOD count
//!   CTRL, SPRS as above, but each SPRS carries POLY (faces) and VERT
//!   (u16 u, u16 v, f32 nx, ny, nz, u16 index-table index)
//!   ITAB  u32 size, ceil(frames / 128) * index count * u32
//!   GEOM  u32 size, geometry count * (u32 packed xyz, u8 frame base)
//!   VGEO  u32 size, index count * frame count * u8
//! ```
//!
//! `size` counts the chunk's own tag and size word. Strings are NUL
//! terminated and read as Latin-1, as the originals are.
//!
//! An animated vertex's position is
//! `geometry[itab[frame / 128][index] + vgeo[index][frame]]`, decoded from ten
//! bits per axis: `((bits - 512) / 511) * scale - translation`.
//!
//! # What is not established
//!
//! - The meaning of the `HEAD` "one", the `CTRL` records, the mm factor and
//!   the frame factor function.
//! - The texture names in `MAT2` are bare stems (`impback`); the install does
//!   not ship a `.kmf` skin texture under that name here, so nothing is
//!   claimed about how they resolve.
//! - Whether the original eased between `frame base` keyframes. A straight
//!   blend is implemented ([`Anim::vertex_position_at`]); the shipped entries
//!   only establish when each key starts.

#![forbid(unsafe_code)]

/// Leading bytes of a compressed WAD entry.
pub const COMPRESSED_PREFIX: [u8; 2] = [0x10, 0xFB];

/// Why a mesh or its compressed wrapper could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KmfError {
    /// The blob does not start with the compression prefix.
    NotCompressed,
    /// A compressed blob ended before its token stream did.
    Truncated,
    /// A back-reference pointed before the start of the output.
    BadBackReference,
    /// The token stream produced more or fewer bytes than the header declared.
    SizeMismatch { declared: usize, produced: usize },
    /// The decompressed data is shorter than a field needs.
    EndOfData { at: usize },
    /// A chunk tag was not the one the layout requires.
    UnexpectedTag {
        expected: &'static str,
        found: [u8; 4],
        at: usize,
    },
    /// A string was not terminated before the end of the data.
    UnterminatedString { at: usize },
    /// A declared count or index cannot fit the data.
    Implausible { what: &'static str, value: usize },
    /// A triangle referred to a vertex outside its group.
    BadVertexIndex { group: usize, index: u8, count: usize },
}

impl core::fmt::Display for KmfError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            KmfError::NotCompressed => write!(f, "missing 10 FB compression prefix"),
            KmfError::Truncated => write!(f, "compressed data ends mid-token"),
            KmfError::BadBackReference => write!(f, "back-reference before the output start"),
            KmfError::SizeMismatch { declared, produced } => write!(
                f,
                "declared {declared} decompressed bytes, produced {produced}"
            ),
            KmfError::EndOfData { at } => write!(f, "data ends at {at:#x}"),
            KmfError::UnexpectedTag {
                expected,
                found,
                at,
            } => write!(
                f,
                "expected {expected} at {at:#x}, found {}",
                String::from_utf8_lossy(found)
            ),
            KmfError::UnterminatedString { at } => write!(f, "string at {at:#x} is not terminated"),
            KmfError::Implausible { what, value } => write!(f, "implausible {what}: {value}"),
            KmfError::BadVertexIndex {
                group,
                index,
                count,
            } => write!(
                f,
                "group {group} triangle uses vertex {index} of {count}"
            ),
        }
    }
}

impl std::error::Error for KmfError {}

/// True when `bytes` carries the compressed-entry prefix.
pub fn is_compressed(bytes: &[u8]) -> bool {
    bytes.len() >= 5 && bytes[..2] == COMPRESSED_PREFIX
}

/// Decompress one WAD entry. The token format is the one the retail WAD uses
/// for its mesh payloads.
pub fn decompress(bytes: &[u8]) -> Result<Vec<u8>, KmfError> {
    if !is_compressed(bytes) {
        return Err(KmfError::NotCompressed);
    }
    let declared =
        ((bytes[2] as usize) << 16) | ((bytes[3] as usize) << 8) | bytes[4] as usize;
    let mut out: Vec<u8> = Vec::with_capacity(declared);
    let mut at = 5usize;
    let mut done = false;

    while !done {
        if at >= bytes.len() {
            return Err(KmfError::Truncated);
        }
        let flag = bytes[at];
        at += 1;

        if flag & 0x80 == 0 {
            // One literal byte store plus a short back-reference.
            let low = *bytes.get(at).ok_or(KmfError::Truncated)?;
            at += 1;
            literal_run(bytes, &mut out, &mut at, (flag & 3) as usize)?;
            let distance = (((flag as usize) & 0x60) << 3) + low as usize + 1;
            let length = (((flag as usize) >> 2) & 7) + 3;
            back_reference(&mut out, distance, length)?;
        } else if flag & 0x40 == 0 {
            let high = *bytes.get(at).ok_or(KmfError::Truncated)?;
            at += 1;
            let low = *bytes.get(at).ok_or(KmfError::Truncated)?;
            at += 1;
            literal_run(bytes, &mut out, &mut at, (high >> 6) as usize)?;
            let distance = (((high as usize) & 0x3F) << 8) + low as usize + 1;
            let length = ((flag as usize) & 0x3F) + 4;
            back_reference(&mut out, distance, length)?;
        } else if flag & 0x20 == 0 {
            let a = *bytes.get(at).ok_or(KmfError::Truncated)?;
            at += 1;
            let b = *bytes.get(at).ok_or(KmfError::Truncated)?;
            at += 1;
            let c = *bytes.get(at).ok_or(KmfError::Truncated)?;
            at += 1;
            literal_run(bytes, &mut out, &mut at, (flag & 3) as usize)?;
            let distance = (((flag as usize) & 0x10) << 12) + ((a as usize) << 8) + b as usize + 1;
            let length = c as usize + (((flag as usize) & 0x0C) << 6) + 5;
            back_reference(&mut out, distance, length)?;
        } else {
            let mut count = ((flag as usize) & 0x1F) * 4 + 4;
            if count > 0x70 {
                done = true;
                count = (flag & 3) as usize;
            }
            literal_run(bytes, &mut out, &mut at, count)?;
        }
        if out.len() > declared {
            return Err(KmfError::SizeMismatch {
                declared,
                produced: out.len(),
            });
        }
    }

    if out.len() != declared {
        return Err(KmfError::SizeMismatch {
            declared,
            produced: out.len(),
        });
    }
    Ok(out)
}

fn literal_run(
    bytes: &[u8],
    out: &mut Vec<u8>,
    at: &mut usize,
    count: usize,
) -> Result<(), KmfError> {
    let end = at.checked_add(count).ok_or(KmfError::Truncated)?;
    let slice = bytes.get(*at..end).ok_or(KmfError::Truncated)?;
    out.extend_from_slice(slice);
    *at = end;
    Ok(())
}

fn back_reference(out: &mut Vec<u8>, distance: usize, length: usize) -> Result<(), KmfError> {
    if distance == 0 || distance > out.len() {
        return Err(KmfError::BadBackReference);
    }
    let mut from = out.len() - distance;
    for _ in 0..length {
        let byte = out[from];
        out.push(byte);
        from += 1;
    }
    Ok(())
}

/// Which kind of model a KMF file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A static mesh with float positions.
    Mesh,
    /// A vertex-animated mesh with packed keyframes.
    Anim,
    /// A group of positioned meshes.
    Group,
}

/// One material record.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// Material name as stored (often the part name followed by the texture
    /// stem, e.g. `backimpback`).
    pub name: String,
    /// Texture stems referenced by the material.
    pub textures: Vec<String>,
    /// Material flags.
    pub flags: u32,
    /// Emissive strength.
    pub emissive: f32,
    /// Specular strength.
    pub specular: f32,
    /// Environment map name.
    pub env_map: String,
}

/// One static mesh vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    /// Index into [`StaticMesh::geometry`].
    pub geometry_index: u16,
    /// Horizontal texture coordinate, 15-bit.
    pub u: u16,
    /// Vertical texture coordinate, 15-bit.
    pub v: u16,
    /// Vertex normal.
    pub normal: [f32; 3],
}

/// One animated mesh vertex.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimVertex {
    /// Horizontal texture coordinate, 15-bit.
    pub u: u16,
    /// Vertical texture coordinate, 15-bit.
    pub v: u16,
    /// Vertex normal.
    pub normal: [f32; 3],
    /// Which entry of [`Anim::itab`] and [`Anim::vgeo`] locates the position.
    pub itab_index: u16,
}

/// A triangle soup sharing one material.
#[derive(Debug, Clone, PartialEq)]
pub struct Group<V> {
    /// Index into [`Kmf::materials`].
    pub material: u32,
    /// Triangles as indices into this group's vertex list, all LODs in order.
    pub triangles: Vec<[u8; 3]>,
    /// Face count of each LOD, so a renderer can take just the first one.
    pub lod_faces: Vec<usize>,
    /// The group's own vertices.
    pub vertices: Vec<V>,
    /// The shipped `mm` factor.
    pub mm_factor: f32,
}

/// A static mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticMesh {
    /// Mesh name.
    pub name: String,
    /// Object translation.
    pub position: [f32; 3],
    /// Object scale.
    pub scale: f32,
    /// Triangles and their vertices.
    pub groups: Vec<Group<Vertex>>,
    /// Shared float positions.
    pub geometry: Vec<[f32; 3]>,
}

/// One packed animation keyframe position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackedVertex {
    /// Ten bits per axis, z in the high bits and x in the low bits.
    pub coords: u32,
    /// Which keyframe this entry belongs to.
    pub frame_base: u8,
}

impl PackedVertex {
    /// Decode the position, applying `scale` and subtracting `translation`.
    pub fn position(&self, scale: f32, translation: [f32; 3]) -> [f32; 3] {
        let axis = |shift: u32| {
            let bits = ((self.coords >> shift) & 0x3FF) as i32 - 512;
            bits as f32 / 511.0 * scale
        };
        [
            axis(20) - translation[0],
            axis(10) - translation[1],
            axis(0) - translation[2],
        ]
    }
}

/// A vertex-animated mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct Anim {
    /// Mesh name.
    pub name: String,
    /// Number of frames.
    pub frames: u32,
    /// Number of entries in the index tables.
    pub indices: u32,
    /// Object translation.
    pub position: [f32; 3],
    /// Shipped cube scale.
    pub cube_scale: f32,
    /// Object scale.
    pub scale: f32,
    /// Triangles and their vertices.
    pub groups: Vec<Group<AnimVertex>>,
    /// Per-128-frame geometry bases: `chunks * indices` entries.
    pub itab: Vec<u32>,
    /// Keyframe positions.
    pub geometry: Vec<PackedVertex>,
    /// Per-index, per-frame offsets into [`Anim::geometry`]: `indices * frames`.
    pub vgeo: Vec<u8>,
}

impl Anim {
    /// Position of the vertex with `itab_index` on `frame`.
    ///
    /// Returns `None` when the shipped tables point outside the geometry,
    /// which the tests check never happens for the retail meshes.
    pub fn vertex_position(&self, itab_index: u16, frame: u32) -> Option<[f32; 3]> {
        if frame >= self.frames || self.indices == 0 {
            return None;
        }
        let index = itab_index as usize;
        if index >= self.indices as usize {
            return None;
        }
        let chunk = (frame / 128) as usize;
        let base = *self.itab.get(chunk * self.indices as usize + index)? as usize;
        let offset = *self
            .vgeo
            .get(index * self.frames as usize + frame as usize)? as usize;
        let packed = self.geometry.get(base + offset)?;
        Some(packed.position(self.scale, self.position))
    }

    /// Position of the vertex with `itab_index` at a fractional `frame`.
    ///
    /// Every geometry entry records the frame it starts on, and an index's
    /// keyframes are consecutive entries, so a frame between two keys is the
    /// straight-line blend of their decoded positions. Whether the original
    /// eased between keys rather than blending linearly is not established.
    pub fn vertex_position_at(&self, itab_index: u16, frame: f32) -> Option<[f32; 3]> {
        if self.frames == 0 || self.indices == 0 || !frame.is_finite() {
            return None;
        }
        let frame = frame.rem_euclid(self.frames as f32);
        let index = itab_index as usize;
        if index >= self.indices as usize {
            return None;
        }
        let whole = frame.floor() as u32;
        let local = frame - whole as f32 + (whole % 128) as f32;
        let chunk = (whole / 128) as usize;
        let base = *self.itab.get(chunk * self.indices as usize + index)? as usize;
        let offset = *self
            .vgeo
            .get(index * self.frames as usize + whole as usize)? as usize;
        let first = self.geometry.get(base + offset)?;
        let mut position = first.position(self.scale, self.position);
        let start = first.frame_base as f32;
        if local <= start {
            return Some(position);
        }
        let Some(next) = self.geometry.get(base + offset + 1) else {
            return Some(position);
        };
        let end = next.frame_base as f32;
        if end <= start || local >= end {
            return Some(position);
        }
        let t = (local - start) / (end - start);
        let other = next.position(self.scale, self.position);
        for axis in 0..3 {
            position[axis] += (other[axis] - position[axis]) * t;
        }
        Some(position)
    }
}

/// One positioned model in a group file.
#[derive(Debug, Clone, PartialEq)]
pub struct Grop {
    /// Model name.
    pub name: String,
    /// Its position within the group.
    pub position: [f32; 3],
}

/// A parsed `.kmf` file.
#[derive(Debug, Clone, PartialEq)]
pub struct Kmf {
    /// File version, 17 in retail data.
    pub version: u32,
    /// What the file holds.
    pub kind: Kind,
    /// Material table.
    pub materials: Vec<Material>,
    /// The static mesh, for [`Kind::Mesh`].
    pub mesh: Option<StaticMesh>,
    /// The animated mesh, for [`Kind::Anim`].
    pub anim: Option<Anim>,
    /// The positioned models, for [`Kind::Group`].
    pub grops: Vec<Grop>,
}

/// Parse an already decompressed `.kmf` payload.
pub fn parse(bytes: &[u8]) -> Result<Kmf, KmfError> {
    let mut reader = Reader::new(bytes);

    reader.tag("KMSH")?;
    let _size = reader.u32()?;
    let version = reader.u32()?;

    reader.tag("HEAD")?;
    let _head_size = reader.u32()?;
    let format = reader.u32()?;
    let _one = reader.u32()?;
    let kind = match format {
        1 => Kind::Mesh,
        2 => Kind::Anim,
        3 => Kind::Group,
        other => return Err(KmfError::Implausible { what: "model kind", value: other as usize }),
    };

    let mut materials = Vec::new();
    if kind != Kind::Group {
        reader.tag("MATL")?;
        let _matl_size = reader.u32()?;
        let count = reader.count("material count")?;
        materials.reserve(count);
        for _ in 0..count {
            reader.tag("MAT2")?;
            let _mat2_size = reader.u32()?;
            let name = reader.string()?;
            let textures = reader.string_list("texture count")?;
            let flags = reader.u32()?;
            let emissive = reader.f32()?;
            let specular = reader.f32()?;
            let env_map = reader.string()?;
            materials.push(Material {
                name,
                textures,
                flags,
                emissive,
                specular,
                env_map,
            });
        }
    }

    let mut mesh = None;
    let mut anim = None;
    let mut grops = Vec::new();
    match kind {
        Kind::Mesh => mesh = Some(parse_static_mesh(&mut reader)?),
        Kind::Anim => anim = Some(parse_anim(&mut reader)?),
        Kind::Group => grops = parse_group(&mut reader)?,
    }

    Ok(Kmf {
        version,
        kind,
        materials,
        mesh,
        anim,
        grops,
    })
}

fn parse_group(reader: &mut Reader<'_>) -> Result<Vec<Grop>, KmfError> {
    reader.tag("GROP")?;
    let _grop_size = reader.u32()?;
    reader.tag("HEAD")?;
    let _head_size = reader.u32()?;
    let count = reader.count("element count")?;
    let mut grops = Vec::with_capacity(count);
    for _ in 0..count {
        reader.tag("ELEM")?;
        let _size = reader.u32()?;
        grops.push(Grop {
            name: reader.string()?,
            position: reader.vec3()?,
        });
    }
    Ok(grops)
}

fn parse_static_mesh(reader: &mut Reader<'_>) -> Result<StaticMesh, KmfError> {
    reader.tag("MESH")?;
    let _mesh_size = reader.u32()?;

    reader.tag("HEAD")?;
    let _head_size = reader.u32()?;
    let name = reader.string()?;
    let sprites = reader.count("sprite count")?;
    let geometry_count = reader.count("geometry count")?;
    let position = reader.vec3()?;
    let scale = reader.f32()?;
    let lods = reader.count("LOD count")?;

    reader.tag("CTRL")?;
    let _ctrl_size = reader.u32()?;
    let controls = reader.count("control count")?;
    for _ in 0..controls {
        let _a = reader.u32()?;
        let _b = reader.u32()?;
    }

    reader.tag("SPRS")?;
    let _sprs_size = reader.u32()?;
    let (face_counts, vertex_counts, mm_factors) = parse_sprite_headers(reader, sprites, lods)?;

    let mut groups = Vec::with_capacity(sprites);
    for sprite in 0..sprites {
        reader.tag("SPRS")?;
        let _size = reader.u32()?;
        let material = reader.u32()?;
        let mut triangles = Vec::new();
        for lod in 0..lods {
            let faces = face_counts[sprite][lod];
            triangles.reserve(faces);
            for _ in 0..faces {
                let a = reader.u8()?;
                let b = reader.u8()?;
                let c = reader.u8()?;
                triangles.push([a, b, c]);
            }
        }
        let count = vertex_counts[sprite];
        let mut vertices = Vec::with_capacity(count);
        for _ in 0..count {
            vertices.push(Vertex {
                geometry_index: reader.u16()?,
                u: reader.u16()?,
                v: reader.u16()?,
                normal: reader.vec3()?,
            });
        }
        check_triangles(sprite, &triangles, count)?;
        groups.push(Group {
            material,
            triangles,
            lod_faces: face_counts[sprite].clone(),
            vertices,
            mm_factor: mm_factors[sprite],
        });
    }

    reader.tag("GEOM")?;
    let _geom_size = reader.u32()?;
    let mut geometry = Vec::with_capacity(geometry_count);
    for _ in 0..geometry_count {
        geometry.push(reader.vec3()?);
    }
    for (sprite, group) in groups.iter().enumerate() {
        for vertex in &group.vertices {
            if vertex.geometry_index as usize >= geometry.len() {
                return Err(KmfError::Implausible {
                    what: "geometry index",
                    value: sprite * 1000 + vertex.geometry_index as usize,
                });
            }
        }
    }

    Ok(StaticMesh {
        name,
        position,
        scale,
        groups,
        geometry,
    })
}

fn parse_anim(reader: &mut Reader<'_>) -> Result<Anim, KmfError> {
    reader.tag("ANIM")?;
    let _anim_size = reader.u32()?;

    reader.tag("HEAD")?;
    let _head_size = reader.u32()?;
    let name = reader.string()?;
    let sprites = reader.count("sprite count")?;
    let frames = reader.count("frame count")? as u32;
    let indices = reader.count("index count")? as u32;
    let geometry_count = reader.count("geometry count")?;
    let _frame_factor = reader.u32()?;
    let position = reader.vec3()?;
    let cube_scale = reader.f32()?;
    let scale = reader.f32()?;
    let lods = reader.count("LOD count")?;

    reader.tag("CTRL")?;
    let _ctrl_size = reader.u32()?;
    let controls = reader.count("control count")?;
    for _ in 0..controls {
        let _a = reader.u32()?;
        let _b = reader.u32()?;
    }

    reader.tag("SPRS")?;
    let _sprs_size = reader.u32()?;
    let (face_counts, vertex_counts, mm_factors) = parse_sprite_headers(reader, sprites, lods)?;

    let mut groups = Vec::with_capacity(sprites);
    for sprite in 0..sprites {
        reader.tag("SPRS")?;
        let _size = reader.u32()?;
        let material = reader.u32()?;

        reader.tag("POLY")?;
        let _poly_size = reader.u32()?;
        let mut triangles = Vec::new();
        for lod in 0..lods {
            let faces = face_counts[sprite][lod];
            triangles.reserve(faces);
            for _ in 0..faces {
                let a = reader.u8()?;
                let b = reader.u8()?;
                let c = reader.u8()?;
                triangles.push([a, b, c]);
            }
        }

        reader.tag("VERT")?;
        let _vert_size = reader.u32()?;
        let count = vertex_counts[sprite];
        let mut vertices = Vec::with_capacity(count);
        for _ in 0..count {
            vertices.push(AnimVertex {
                u: reader.u16()?,
                v: reader.u16()?,
                normal: reader.vec3()?,
                itab_index: reader.u16()?,
            });
        }
        check_triangles(sprite, &triangles, count)?;
        groups.push(Group {
            material,
            triangles,
            lod_faces: face_counts[sprite].clone(),
            vertices,
            mm_factor: mm_factors[sprite],
        });
    }

    reader.tag("ITAB")?;
    let _itab_size = reader.u32()?;
    // The table has no count of its own; its length follows from the mesh.
    let chunks = ((frames as usize).saturating_sub(1)) / 128 + 1;
    let itab_entries = chunks * indices as usize;
    let mut itab = Vec::with_capacity(itab_entries);
    for _ in 0..itab_entries {
        itab.push(reader.u32()?);
    }

    reader.tag("GEOM")?;
    let _geom_size = reader.u32()?;
    let mut geometry = Vec::with_capacity(geometry_count);
    for _ in 0..geometry_count {
        geometry.push(PackedVertex {
            coords: reader.u32()?,
            frame_base: reader.u8()?,
        });
    }

    reader.tag("VGEO")?;
    let _vgeo_size = reader.u32()?;
    // One byte per index per frame, with no count field.
    let vgeo_count = indices as usize * frames as usize;
    let mut vgeo = Vec::with_capacity(vgeo_count);
    for _ in 0..vgeo_count {
        vgeo.push(reader.u8()?);
    }

    for (sprite, group) in groups.iter().enumerate() {
        for vertex in &group.vertices {
            if vertex.itab_index as u32 >= indices {
                return Err(KmfError::Implausible {
                    what: "index table index",
                    value: sprite * 10_000 + vertex.itab_index as usize,
                });
            }
        }
    }

    Ok(Anim {
        name,
        frames,
        indices,
        position,
        cube_scale,
        scale,
        groups,
        itab,
        geometry,
        vgeo,
    })
}

/// Read the `SPHD` block shared by static and animated meshes.
fn parse_sprite_headers(
    reader: &mut Reader<'_>,
    sprites: usize,
    lods: usize,
) -> Result<(Vec<Vec<usize>>, Vec<usize>, Vec<f32>), KmfError> {
    let mut face_counts = Vec::with_capacity(sprites);
    let mut vertex_counts = Vec::with_capacity(sprites);
    let mut mm_factors = Vec::with_capacity(sprites);
    for _ in 0..sprites {
        reader.tag("SPHD")?;
        let _size = reader.u32()?;
        let mut faces = Vec::with_capacity(lods);
        for _ in 0..lods {
            faces.push(reader.count("face count")?);
        }
        face_counts.push(faces);
        vertex_counts.push(reader.count("vertex count")?);
        mm_factors.push(reader.f32()?);
    }
    Ok((face_counts, vertex_counts, mm_factors))
}

fn check_triangles(group: usize, triangles: &[[u8; 3]], vertices: usize) -> Result<(), KmfError> {
    for triangle in triangles {
        for &index in triangle {
            if index as usize >= vertices {
                return Err(KmfError::BadVertexIndex {
                    group,
                    index,
                    count: vertices,
                });
            }
        }
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], KmfError> {
        let end = self.at.checked_add(count).ok_or(KmfError::EndOfData { at: self.at })?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or(KmfError::EndOfData { at: self.at })?;
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, KmfError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, KmfError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, KmfError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn f32(&mut self) -> Result<f32, KmfError> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn vec3(&mut self) -> Result<[f32; 3], KmfError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn count(&mut self, what: &'static str) -> Result<usize, KmfError> {
        let value = self.u32()? as usize;
        // Every count is bounded by the bytes that remain, since each element
        // is at least one byte. This keeps a corrupt file from reserving
        // gigabytes.
        if value > self.bytes.len() - self.at + 1 {
            return Err(KmfError::Implausible { what, value });
        }
        Ok(value)
    }

    fn tag(&mut self, expected: &'static str) -> Result<(), KmfError> {
        let at = self.at;
        let bytes = self.take(4)?;
        let found = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if &found != expected.as_bytes() {
            return Err(KmfError::UnexpectedTag {
                expected,
                found,
                at,
            });
        }
        Ok(())
    }

    fn string(&mut self) -> Result<String, KmfError> {
        let start = self.at;
        let rest = self
            .bytes
            .get(start..)
            .ok_or(KmfError::EndOfData { at: start })?;
        let end = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or(KmfError::UnterminatedString { at: start })?;
        self.at = start + end + 1;
        Ok(rest[..end].iter().map(|&b| b as char).collect())
    }

    fn string_list(&mut self, what: &'static str) -> Result<Vec<String>, KmfError> {
        let count = self.count(what)?;
        let mut strings = Vec::with_capacity(count);
        for _ in 0..count {
            strings.push(self.string()?);
        }
        Ok(strings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_uncompressed_data() {
        assert!(!is_compressed(b"KMSH"));
        assert_eq!(decompress(b"KMSH\0\0\0\0"), Err(KmfError::NotCompressed));
    }

    #[test]
    fn rejects_truncated_stream() {
        let bytes = [0x10, 0xFB, 0x00, 0x00, 0x10, 0xE0];
        assert_eq!(decompress(&bytes), Err(KmfError::Truncated));
    }

    #[test]
    fn rejects_back_reference_before_start() {
        // A token with no literals and a distance of one, at the start.
        let bytes = [0x10, 0xFB, 0x00, 0x00, 0x10, 0x00, 0x00];
        assert_eq!(decompress(&bytes), Err(KmfError::BadBackReference));
    }

    #[test]
    fn rejects_foreign_magic() {
        assert!(matches!(
            parse(b"NOPE"),
            Err(KmfError::UnexpectedTag { expected: "KMSH", .. })
        ));
    }

    fn packed(x: u32, y: u32, z: u32) -> u32 {
        (x << 20) | (y << 10) | z
    }

    #[test]
    fn blends_between_keyframes() {
        // One vertex with two keys: x = 0 from frame 0, x = 1 from frame 2.
        let anim = Anim {
            name: "test".to_string(),
            frames: 4,
            indices: 1,
            position: [0.0; 3],
            cube_scale: 1.0,
            scale: 1.0,
            groups: Vec::new(),
            itab: vec![0],
            geometry: vec![
                PackedVertex {
                    coords: packed(512, 512, 512),
                    frame_base: 0,
                },
                PackedVertex {
                    coords: packed(1023, 512, 512),
                    frame_base: 2,
                },
            ],
            vgeo: vec![0, 0, 1, 1],
        };
        let at = |frame| anim.vertex_position_at(0, frame).unwrap()[0];
        assert!((at(0.0) - 0.0).abs() < 1e-6, "{}", at(0.0));
        assert!((at(1.0) - 0.5).abs() < 1e-6, "{}", at(1.0));
        assert!((at(1.5) - 0.75).abs() < 1e-6, "{}", at(1.5));
        assert!((at(2.0) - 1.0).abs() < 1e-6, "{}", at(2.0));
        // Wrapping past the last frame returns to the first.
        assert!((at(4.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn unpacks_a_literal_run() {
        // 0xE3 copies 16 literals, 0xFF ends the stream with 3 more.
        let mut bytes = vec![0x10, 0xFB, 0x00, 0x00, 0x13, 0xE3];
        bytes.extend_from_slice(b"KMSH000000000000");
        bytes.extend_from_slice(&[0xFF, b'a', b'b', b'c']);
        let out = decompress(&bytes).expect("literal run");
        assert_eq!(out, b"KMSH000000000000abc");
    }
}
