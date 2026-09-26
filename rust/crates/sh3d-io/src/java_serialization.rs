use crate::Sh3dError;
use std::collections::BTreeMap;

const STREAM_MAGIC: u16 = 0xACED;
const STREAM_VERSION: u16 = 5;
const BASE_WIRE_HANDLE: u32 = 0x7E0000;

const TC_NULL: u8 = 0x70;
const TC_REFERENCE: u8 = 0x71;
const TC_CLASSDESC: u8 = 0x72;
const TC_OBJECT: u8 = 0x73;
const TC_STRING: u8 = 0x74;
const TC_ARRAY: u8 = 0x75;
const TC_CLASS: u8 = 0x76;
const TC_BLOCKDATA: u8 = 0x77;
const TC_ENDBLOCKDATA: u8 = 0x78;
const TC_RESET: u8 = 0x79;
const TC_BLOCKDATALONG: u8 = 0x7A;
const TC_EXCEPTION: u8 = 0x7B;
const TC_LONGSTRING: u8 = 0x7C;
const TC_PROXYCLASSDESC: u8 = 0x7D;
const TC_ENUM: u8 = 0x7E;

pub(crate) const SC_WRITE_METHOD: u8 = 0x01;
pub(crate) const SC_SERIALIZABLE: u8 = 0x02;
pub(crate) const SC_EXTERNALIZABLE: u8 = 0x04;
pub(crate) const SC_BLOCK_DATA: u8 = 0x08;
pub(crate) const SC_ENUM: u8 = 0x10;
const KNOWN_CLASS_FLAGS: u8 =
    SC_WRITE_METHOD | SC_SERIALIZABLE | SC_EXTERNALIZABLE | SC_BLOCK_DATA | SC_ENUM;

#[derive(Debug, Clone, Copy)]
pub(crate) struct JavaStreamLimits {
    pub max_input_bytes: usize,
    pub max_handles: usize,
    pub max_depth: usize,
    pub max_array_length: usize,
    pub max_string_bytes: usize,
    pub max_block_bytes: usize,
    pub max_fields_per_class: usize,
    pub max_annotations: usize,
}

impl Default for JavaStreamLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 256 * 1024 * 1024,
            max_handles: 1_000_000,
            max_depth: 256,
            max_array_length: 16_000_000,
            max_string_bytes: 64 * 1024 * 1024,
            max_block_bytes: 64 * 1024 * 1024,
            max_fields_per_class: 4096,
            max_annotations: 1_000_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JavaValue {
    Null,
    Handle(usize),
    Byte(i8),
    Char(u16),
    Double(f64),
    Float(f32),
    Int(i32),
    Long(i64),
    Short(i16),
    Boolean(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JavaAnnotation {
    Value(JavaValue),
    Block(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JavaFieldDesc {
    pub type_code: u8,
    pub name: String,
    pub class_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JavaClassDesc {
    pub name: String,
    pub serial_version_uid: i64,
    pub flags: u8,
    pub fields: Vec<JavaFieldDesc>,
    pub annotations: Vec<JavaAnnotation>,
    pub super_desc: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JavaClassData {
    pub class_desc: usize,
    pub fields: BTreeMap<String, JavaValue>,
    pub annotations: Vec<JavaAnnotation>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JavaArray {
    Byte(Vec<i8>),
    Char(Vec<u16>),
    Double(Vec<f64>),
    Float(Vec<f32>),
    Int(Vec<i32>),
    Long(Vec<i64>),
    Short(Vec<i16>),
    Boolean(Vec<bool>),
    Object(Vec<JavaValue>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JavaNode {
    Pending,
    String(String),
    ClassDesc(JavaClassDesc),
    Object {
        class_desc: usize,
        data: Vec<JavaClassData>,
    },
    Array {
        class_desc: usize,
        values: JavaArray,
    },
    Enum {
        class_desc: usize,
        constant: String,
    },
    Class {
        class_desc: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JavaStream {
    pub root: JavaValue,
    pub handles: Vec<JavaNode>,
}

impl JavaStream {
    pub fn node(&self, handle: usize) -> Result<&JavaNode, Sh3dError> {
        self.handles.get(handle).ok_or_else(|| {
            Sh3dError::JavaSerialization(format!("invalid internal handle index {handle}"))
        })
    }

    pub fn string(&self, value: &JavaValue) -> Option<&str> {
        let JavaValue::Handle(handle) = value else {
            return None;
        };
        match self.handles.get(*handle) {
            Some(JavaNode::String(value)) => Some(value),
            _ => None,
        }
    }

    pub fn class_desc(&self, handle: usize) -> Result<&JavaClassDesc, Sh3dError> {
        match self.node(handle)? {
            JavaNode::ClassDesc(desc) => Ok(desc),
            _ => Err(Sh3dError::JavaSerialization(format!(
                "handle {handle} isn't a class descriptor"
            ))),
        }
    }
}

pub(crate) fn decode_java_stream(
    input: &[u8],
    limits: JavaStreamLimits,
) -> Result<JavaStream, Sh3dError> {
    if input.len() > limits.max_input_bytes {
        return Err(Sh3dError::JavaSerialization(format!(
            "stream has {} bytes, limit is {}",
            input.len(),
            limits.max_input_bytes
        )));
    }
    Parser {
        input,
        offset: 0,
        handles: Vec::new(),
        limits,
    }
    .parse()
}

/// Encodes the identity-preserving raw graph produced by [`decode_java_stream`].
///
/// This is deliberately a graph encoder rather than a serde-style object writer:
/// Java serialization assigns handles while class descriptors and object bodies
/// are still being written, and cyclic Sweet Home 3D wall graphs rely on those
/// assignment points. Field type-signature strings and enum names aren't retained
/// as first-class references by the decoder, so the encoder emits fresh strings
/// for them. This preserves the decoded object graph and Java readability, though
/// it doesn't promise byte-for-byte reproduction of an input stream.
pub(crate) fn encode_java_stream(
    stream: &JavaStream,
    limits: JavaStreamLimits,
) -> Result<Vec<u8>, Sh3dError> {
    if stream.handles.len() > limits.max_handles {
        return Err(Sh3dError::JavaSerialization(format!(
            "graph has {} handles, limit is {}",
            stream.handles.len(),
            limits.max_handles
        )));
    }
    let mut encoder = Encoder {
        stream,
        output: Vec::new(),
        source_wire: vec![None; stream.handles.len()],
        emitting: vec![false; stream.handles.len()],
        next_wire_handle: 0,
        limits,
    };
    encoder.write_u16(STREAM_MAGIC)?;
    encoder.write_u16(STREAM_VERSION)?;
    encoder.write_object_value(&stream.root, 0)?;
    Ok(encoder.output)
}

struct Encoder<'a> {
    stream: &'a JavaStream,
    output: Vec<u8>,
    source_wire: Vec<Option<u32>>,
    emitting: Vec<bool>,
    next_wire_handle: u32,
    limits: JavaStreamLimits,
}

impl Encoder<'_> {
    fn write_object_value(&mut self, value: &JavaValue, depth: usize) -> Result<(), Sh3dError> {
        self.check_depth(depth)?;
        match value {
            JavaValue::Null => self.write_u8(TC_NULL),
            JavaValue::Handle(handle) => self.write_handle(*handle, depth + 1),
            _ => Err(self.error("primitive appeared where an object value was required")),
        }
    }

    fn write_handle(&mut self, handle: usize, depth: usize) -> Result<(), Sh3dError> {
        self.check_depth(depth)?;
        if let Some(wire) = self.source_wire.get(handle).copied().flatten() {
            self.write_u8(TC_REFERENCE)?;
            return self.write_u32(wire);
        }
        let node = self
            .stream
            .handles
            .get(handle)
            .cloned()
            .ok_or_else(|| self.error(format!("invalid internal handle index {handle}")))?;
        if matches!(node, JavaNode::Pending) {
            return Err(self.error(format!("handle {handle} is still pending")));
        }
        if self.emitting[handle] {
            return Err(self.error(format!(
                "handle {handle} was referenced before its Java wire handle was assigned"
            )));
        }
        self.emitting[handle] = true;
        let result = match node {
            JavaNode::Pending => unreachable!(),
            JavaNode::String(value) => self.write_string_node(handle, &value),
            JavaNode::ClassDesc(desc) => self.write_class_desc(handle, &desc, depth + 1),
            JavaNode::Object { class_desc, data } => {
                self.write_object(handle, class_desc, &data, depth + 1)
            }
            JavaNode::Array { class_desc, values } => {
                self.write_array(handle, class_desc, &values, depth + 1)
            }
            JavaNode::Enum {
                class_desc,
                constant,
            } => self.write_enum(handle, class_desc, &constant, depth + 1),
            JavaNode::Class { class_desc } => self.write_class(handle, class_desc, depth + 1),
        };
        self.emitting[handle] = false;
        result
    }

    fn write_string_node(&mut self, handle: usize, value: &str) -> Result<(), Sh3dError> {
        let bytes = encode_modified_utf8(value);
        self.check_string_length(bytes.len())?;
        self.write_string_token_and_bytes(&bytes)?;
        self.assign_source_handle(handle).map(|_| ())
    }

    fn write_class_desc(
        &mut self,
        handle: usize,
        desc: &JavaClassDesc,
        depth: usize,
    ) -> Result<(), Sh3dError> {
        self.validate_class_desc(desc)?;
        self.write_u8(TC_CLASSDESC)?;
        self.write_utf(&desc.name)?;
        self.write_i64(desc.serial_version_uid)?;
        self.assign_source_handle(handle)?;
        self.write_u8(desc.flags)?;
        let field_count = u16::try_from(desc.fields.len())
            .map_err(|_| self.error("class field count doesn't fit u16"))?;
        self.write_u16(field_count)?;
        for field in &desc.fields {
            if !matches!(
                field.type_code,
                b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'L' | b'S' | b'Z' | b'['
            ) {
                return Err(
                    self.error(format!("invalid field type code 0x{:02X}", field.type_code))
                );
            }
            self.write_u8(field.type_code)?;
            self.write_utf(&field.name)?;
            if matches!(field.type_code, b'L' | b'[') {
                let class_name = field.class_name.as_deref().ok_or_else(|| {
                    self.error(format!("object field {:?} has no class name", field.name))
                })?;
                self.write_anonymous_string(class_name)?;
            } else if field.class_name.is_some() {
                return Err(self.error(format!(
                    "primitive field {:?} unexpectedly has a class name",
                    field.name
                )));
            }
        }
        self.write_annotations(&desc.annotations, depth + 1)?;
        match desc.super_desc {
            Some(super_desc) => self.write_descriptor(super_desc, depth + 1),
            None => self.write_u8(TC_NULL),
        }
    }

    fn write_object(
        &mut self,
        handle: usize,
        class_desc: usize,
        data: &[JavaClassData],
        depth: usize,
    ) -> Result<(), Sh3dError> {
        self.write_u8(TC_OBJECT)?;
        self.write_descriptor(class_desc, depth + 1)?;
        self.assign_source_handle(handle)?;
        let hierarchy = self.class_hierarchy(class_desc)?;
        for descriptor_handle in &hierarchy {
            let desc = self.class_desc(*descriptor_handle)?.clone();
            let matching: Vec<_> = data
                .iter()
                .filter(|class_data| class_data.class_desc == *descriptor_handle)
                .collect();
            if desc.flags & (SC_SERIALIZABLE | SC_EXTERNALIZABLE) == 0 {
                if !matching.is_empty() {
                    return Err(self.error(format!(
                        "non-serializable class {:?} unexpectedly has class data",
                        desc.name
                    )));
                }
                continue;
            }
            let class_data = match matching.as_slice() {
                [value] => *value,
                [] => {
                    return Err(
                        self.error(format!("object is missing class data for {:?}", desc.name))
                    );
                }
                _ => {
                    return Err(self.error(format!(
                        "object has duplicate class data for {:?}",
                        desc.name
                    )));
                }
            };
            if desc.flags & SC_SERIALIZABLE != 0 {
                for field in &desc.fields {
                    let value = class_data.fields.get(&field.name).ok_or_else(|| {
                        self.error(format!(
                            "object is missing field {:?}.{}",
                            desc.name, field.name
                        ))
                    })?;
                    self.write_field_value(field.type_code, value, depth + 1)?;
                }
                if class_data.fields.len() != desc.fields.len() {
                    return Err(self.error(format!(
                        "object class data for {:?} contains unknown fields",
                        desc.name
                    )));
                }
                if desc.flags & SC_WRITE_METHOD != 0 {
                    self.write_annotations(&class_data.annotations, depth + 1)?;
                } else if !class_data.annotations.is_empty() {
                    return Err(self.error(format!(
                        "class {:?} has annotations without SC_WRITE_METHOD",
                        desc.name
                    )));
                }
            } else {
                if desc.flags & SC_BLOCK_DATA == 0 {
                    return Err(self.error(format!(
                        "old unframed Externalizable class {:?} isn't supported",
                        desc.name
                    )));
                }
                if !class_data.fields.is_empty() {
                    return Err(self.error(format!(
                        "Externalizable class {:?} unexpectedly has fields",
                        desc.name
                    )));
                }
                self.write_annotations(&class_data.annotations, depth + 1)?;
            }
        }
        if data
            .iter()
            .any(|class_data| !hierarchy.contains(&class_data.class_desc))
        {
            return Err(self.error("object contains class data outside its hierarchy"));
        }
        Ok(())
    }

    fn write_array(
        &mut self,
        handle: usize,
        class_desc: usize,
        values: &JavaArray,
        depth: usize,
    ) -> Result<(), Sh3dError> {
        let class_name = self.class_desc(class_desc)?.name.clone();
        let expected = class_name
            .as_bytes()
            .get(1)
            .copied()
            .ok_or_else(|| self.error(format!("invalid array class name {class_name:?}")))?;
        let actual = match values {
            JavaArray::Byte(_) => b'B',
            JavaArray::Char(_) => b'C',
            JavaArray::Double(_) => b'D',
            JavaArray::Float(_) => b'F',
            JavaArray::Int(_) => b'I',
            JavaArray::Long(_) => b'J',
            JavaArray::Short(_) => b'S',
            JavaArray::Boolean(_) => b'Z',
            JavaArray::Object(_) => match expected {
                b'L' | b'[' => expected,
                _ => b'L',
            },
        };
        if expected != actual {
            return Err(self.error(format!(
                "array class {class_name:?} doesn't match stored values"
            )));
        }
        let length = match values {
            JavaArray::Byte(values) => values.len(),
            JavaArray::Char(values) => values.len(),
            JavaArray::Double(values) => values.len(),
            JavaArray::Float(values) => values.len(),
            JavaArray::Int(values) => values.len(),
            JavaArray::Long(values) => values.len(),
            JavaArray::Short(values) => values.len(),
            JavaArray::Boolean(values) => values.len(),
            JavaArray::Object(values) => values.len(),
        };
        if length > self.limits.max_array_length {
            return Err(self.error(format!(
                "array length {length} exceeds limit {}",
                self.limits.max_array_length
            )));
        }
        let length =
            i32::try_from(length).map_err(|_| self.error("array length doesn't fit Java i32"))?;
        self.write_u8(TC_ARRAY)?;
        self.write_descriptor(class_desc, depth + 1)?;
        self.assign_source_handle(handle)?;
        self.write_i32(length)?;
        match values {
            JavaArray::Byte(values) => values
                .iter()
                .try_for_each(|value| self.write_u8(*value as u8)),
            JavaArray::Char(values) => values.iter().try_for_each(|value| self.write_u16(*value)),
            JavaArray::Double(values) => values
                .iter()
                .try_for_each(|value| self.write_u64(value.to_bits())),
            JavaArray::Float(values) => values
                .iter()
                .try_for_each(|value| self.write_u32(value.to_bits())),
            JavaArray::Int(values) => values.iter().try_for_each(|value| self.write_i32(*value)),
            JavaArray::Long(values) => values.iter().try_for_each(|value| self.write_i64(*value)),
            JavaArray::Short(values) => values
                .iter()
                .try_for_each(|value| self.write_u16(*value as u16)),
            JavaArray::Boolean(values) => values
                .iter()
                .try_for_each(|value| self.write_u8(u8::from(*value))),
            JavaArray::Object(values) => values
                .iter()
                .try_for_each(|value| self.write_object_value(value, depth + 1)),
        }
    }

    fn write_enum(
        &mut self,
        handle: usize,
        class_desc: usize,
        constant: &str,
        depth: usize,
    ) -> Result<(), Sh3dError> {
        self.write_u8(TC_ENUM)?;
        self.write_descriptor(class_desc, depth + 1)?;
        self.assign_source_handle(handle)?;
        self.write_anonymous_string(constant)
    }

    fn write_class(
        &mut self,
        handle: usize,
        class_desc: usize,
        depth: usize,
    ) -> Result<(), Sh3dError> {
        self.write_u8(TC_CLASS)?;
        self.write_descriptor(class_desc, depth + 1)?;
        self.assign_source_handle(handle).map(|_| ())
    }

    fn write_descriptor(&mut self, handle: usize, depth: usize) -> Result<(), Sh3dError> {
        if !matches!(
            self.stream.handles.get(handle),
            Some(JavaNode::ClassDesc(_))
        ) {
            return Err(self.error(format!("handle {handle} isn't a class descriptor")));
        }
        self.write_handle(handle, depth)
    }

    fn write_field_value(
        &mut self,
        type_code: u8,
        value: &JavaValue,
        depth: usize,
    ) -> Result<(), Sh3dError> {
        match (type_code, value) {
            (b'B', JavaValue::Byte(value)) => self.write_u8(*value as u8),
            (b'C', JavaValue::Char(value)) => self.write_u16(*value),
            (b'D', JavaValue::Double(value)) => self.write_u64(value.to_bits()),
            (b'F', JavaValue::Float(value)) => self.write_u32(value.to_bits()),
            (b'I', JavaValue::Int(value)) => self.write_i32(*value),
            (b'J', JavaValue::Long(value)) => self.write_i64(*value),
            (b'S', JavaValue::Short(value)) => self.write_u16(*value as u16),
            (b'Z', JavaValue::Boolean(value)) => self.write_u8(u8::from(*value)),
            (b'L' | b'[', JavaValue::Null | JavaValue::Handle(_)) => {
                self.write_object_value(value, depth + 1)
            }
            _ => Err(self.error(format!(
                "field type {} doesn't match stored value {value:?}",
                char::from(type_code)
            ))),
        }
    }

    fn write_annotations(
        &mut self,
        annotations: &[JavaAnnotation],
        depth: usize,
    ) -> Result<(), Sh3dError> {
        if annotations.len() > self.limits.max_annotations {
            return Err(self.error(format!(
                "annotation count {} exceeds limit {}",
                annotations.len(),
                self.limits.max_annotations
            )));
        }
        for annotation in annotations {
            match annotation {
                JavaAnnotation::Value(value) => self.write_object_value(value, depth + 1)?,
                JavaAnnotation::Block(bytes) => {
                    if bytes.len() > self.limits.max_block_bytes {
                        return Err(self.error(format!(
                            "block has {} bytes, limit is {}",
                            bytes.len(),
                            self.limits.max_block_bytes
                        )));
                    }
                    if bytes.len() <= usize::from(u8::MAX) {
                        self.write_u8(TC_BLOCKDATA)?;
                        self.write_u8(bytes.len() as u8)?;
                    } else {
                        self.write_u8(TC_BLOCKDATALONG)?;
                        let length = u32::try_from(bytes.len())
                            .map_err(|_| self.error("block length doesn't fit u32"))?;
                        self.write_u32(length)?;
                    }
                    self.write_bytes(bytes)?;
                }
            }
        }
        self.write_u8(TC_ENDBLOCKDATA)
    }

    fn write_anonymous_string(&mut self, value: &str) -> Result<(), Sh3dError> {
        let bytes = encode_modified_utf8(value);
        self.check_string_length(bytes.len())?;
        self.write_string_token_and_bytes(&bytes)?;
        self.assign_anonymous_handle().map(|_| ())
    }

    fn write_string_token_and_bytes(&mut self, bytes: &[u8]) -> Result<(), Sh3dError> {
        if let Ok(length) = u16::try_from(bytes.len()) {
            self.write_u8(TC_STRING)?;
            self.write_u16(length)?;
        } else {
            self.write_u8(TC_LONGSTRING)?;
            self.write_u64(bytes.len() as u64)?;
        }
        self.write_bytes(bytes)
    }

    fn class_hierarchy(&self, class_desc: usize) -> Result<Vec<usize>, Sh3dError> {
        let mut hierarchy = Vec::new();
        let mut current = Some(class_desc);
        let mut seen = Vec::new();
        while let Some(handle) = current {
            if seen.contains(&handle) {
                return Err(self.error("class descriptor hierarchy contains a cycle"));
            }
            if seen.len() > self.limits.max_depth {
                return Err(self.error(format!(
                    "class hierarchy exceeds depth limit {}",
                    self.limits.max_depth
                )));
            }
            seen.push(handle);
            hierarchy.push(handle);
            current = self.class_desc(handle)?.super_desc;
        }
        hierarchy.reverse();
        Ok(hierarchy)
    }

    fn class_desc(&self, handle: usize) -> Result<&JavaClassDesc, Sh3dError> {
        match self.stream.handles.get(handle) {
            Some(JavaNode::ClassDesc(desc)) => Ok(desc),
            _ => Err(self.error(format!("handle {handle} isn't a class descriptor"))),
        }
    }

    fn validate_class_desc(&self, desc: &JavaClassDesc) -> Result<(), Sh3dError> {
        let field_count = desc.fields.len();
        if desc.flags & !KNOWN_CLASS_FLAGS != 0
            || desc.flags & SC_SERIALIZABLE != 0 && desc.flags & SC_EXTERNALIZABLE != 0
            || desc.flags & SC_WRITE_METHOD != 0 && desc.flags & SC_SERIALIZABLE == 0
            || desc.flags & SC_BLOCK_DATA != 0 && desc.flags & SC_EXTERNALIZABLE == 0
            || desc.flags & SC_ENUM != 0 && desc.flags & SC_SERIALIZABLE == 0
            || desc.flags & SC_ENUM != 0 && field_count != 0
        {
            return Err(self.error(format!(
                "class {:?} has invalid flags 0x{:02X}",
                desc.name, desc.flags
            )));
        }
        if field_count > self.limits.max_fields_per_class || field_count > usize::from(u16::MAX) {
            return Err(self.error(format!(
                "class {:?} declares {field_count} fields, limit is {}",
                desc.name, self.limits.max_fields_per_class
            )));
        }
        Ok(())
    }

    fn assign_source_handle(&mut self, handle: usize) -> Result<u32, Sh3dError> {
        let wire = self.assign_anonymous_handle()?;
        self.source_wire[handle] = Some(wire);
        Ok(wire)
    }

    fn assign_anonymous_handle(&mut self) -> Result<u32, Sh3dError> {
        if self.next_wire_handle as usize >= self.limits.max_handles {
            return Err(self.error(format!(
                "encoded handle count exceeds limit {}",
                self.limits.max_handles
            )));
        }
        let wire = BASE_WIRE_HANDLE
            .checked_add(self.next_wire_handle)
            .ok_or_else(|| self.error("Java wire handle overflow"))?;
        self.next_wire_handle += 1;
        Ok(wire)
    }

    fn check_depth(&self, depth: usize) -> Result<(), Sh3dError> {
        if depth > self.limits.max_depth {
            Err(self.error(format!(
                "nesting depth exceeds limit {}",
                self.limits.max_depth
            )))
        } else {
            Ok(())
        }
    }

    fn check_string_length(&self, length: usize) -> Result<(), Sh3dError> {
        if length > self.limits.max_string_bytes {
            Err(self.error(format!(
                "string has {length} bytes, limit is {}",
                self.limits.max_string_bytes
            )))
        } else {
            Ok(())
        }
    }

    fn write_utf(&mut self, value: &str) -> Result<(), Sh3dError> {
        let bytes = encode_modified_utf8(value);
        self.check_string_length(bytes.len())?;
        let length = u16::try_from(bytes.len())
            .map_err(|_| self.error("modified UTF-8 value doesn't fit Java writeUTF"))?;
        self.write_u16(length)?;
        self.write_bytes(&bytes)
    }

    fn write_u8(&mut self, value: u8) -> Result<(), Sh3dError> {
        self.write_bytes(&[value])
    }

    fn write_u16(&mut self, value: u16) -> Result<(), Sh3dError> {
        self.write_bytes(&value.to_be_bytes())
    }

    fn write_u32(&mut self, value: u32) -> Result<(), Sh3dError> {
        self.write_bytes(&value.to_be_bytes())
    }

    fn write_i32(&mut self, value: i32) -> Result<(), Sh3dError> {
        self.write_bytes(&value.to_be_bytes())
    }

    fn write_u64(&mut self, value: u64) -> Result<(), Sh3dError> {
        self.write_bytes(&value.to_be_bytes())
    }

    fn write_i64(&mut self, value: i64) -> Result<(), Sh3dError> {
        self.write_bytes(&value.to_be_bytes())
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), Sh3dError> {
        let new_length = self
            .output
            .len()
            .checked_add(bytes.len())
            .ok_or_else(|| self.error("encoded stream length overflow"))?;
        if new_length > self.limits.max_input_bytes {
            return Err(self.error(format!(
                "encoded stream exceeds byte limit {}",
                self.limits.max_input_bytes
            )));
        }
        self.output.extend_from_slice(bytes);
        Ok(())
    }

    fn error(&self, message: impl Into<String>) -> Sh3dError {
        Sh3dError::JavaSerialization(format!("encoding Java stream: {}", message.into()))
    }
}

struct Parser<'a> {
    input: &'a [u8],
    offset: usize,
    handles: Vec<JavaNode>,
    limits: JavaStreamLimits,
}

impl Parser<'_> {
    fn parse(mut self) -> Result<JavaStream, Sh3dError> {
        if self.u16()? != STREAM_MAGIC || self.u16()? != STREAM_VERSION {
            return Err(self.error("invalid Java serialization stream header"));
        }
        let root = self.content(0)?;
        if self.offset != self.input.len() {
            return Err(self.error("trailing bytes after root content"));
        }
        if matches!(root, Content::End | Content::Block(_)) {
            return Err(self.error("root content isn't an object value"));
        }
        Ok(JavaStream {
            root: root.into_value().expect("checked value content"),
            handles: self.handles,
        })
    }

    fn content(&mut self, depth: usize) -> Result<Content, Sh3dError> {
        self.check_depth(depth)?;
        let token = self.u8()?;
        match token {
            TC_NULL => Ok(Content::Value(JavaValue::Null)),
            TC_REFERENCE => {
                let wire = self.u32()?;
                let handle = wire
                    .checked_sub(BASE_WIRE_HANDLE)
                    .ok_or_else(|| self.error(format!("invalid reference handle 0x{wire:08X}")))?
                    as usize;
                if handle >= self.handles.len() {
                    return Err(self.error(format!("unknown reference handle 0x{wire:08X}")));
                }
                Ok(Content::Value(JavaValue::Handle(handle)))
            }
            TC_CLASSDESC => self.class_desc(depth + 1).map(Content::Value),
            TC_PROXYCLASSDESC => Err(self.error("proxy class descriptors aren't supported")),
            TC_OBJECT => self.object(depth + 1).map(Content::Value),
            TC_STRING => self.string(false).map(Content::Value),
            TC_LONGSTRING => self.string(true).map(Content::Value),
            TC_ARRAY => self.array(depth + 1).map(Content::Value),
            TC_CLASS => self.class(depth + 1).map(Content::Value),
            TC_ENUM => self.enumeration(depth + 1).map(Content::Value),
            TC_BLOCKDATA => {
                let length = usize::from(self.u8()?);
                self.block(length).map(Content::Block)
            }
            TC_BLOCKDATALONG => {
                let length = self.length_u32("block data", self.limits.max_block_bytes)?;
                self.block(length).map(Content::Block)
            }
            TC_ENDBLOCKDATA => Ok(Content::End),
            TC_RESET => {
                if depth != 0 || !self.handles.is_empty() {
                    Err(self.error("reset token appeared inside an active object graph"))
                } else {
                    self.content(depth)
                }
            }
            TC_EXCEPTION => Err(self.error("exception tokens aren't supported")),
            other => Err(self.error(format!("unknown type code 0x{other:02X}"))),
        }
    }

    fn class_desc(&mut self, depth: usize) -> Result<JavaValue, Sh3dError> {
        let name = self.utf()?;
        let serial_version_uid = self.i64()?;
        let handle = self.reserve()?;
        let flags = self.u8()?;
        let field_count = usize::from(self.u16()?);
        if flags & !KNOWN_CLASS_FLAGS != 0
            || flags & SC_SERIALIZABLE != 0 && flags & SC_EXTERNALIZABLE != 0
            || flags & SC_WRITE_METHOD != 0 && flags & SC_SERIALIZABLE == 0
            || flags & SC_BLOCK_DATA != 0 && flags & SC_EXTERNALIZABLE == 0
            || flags & SC_ENUM != 0 && flags & SC_SERIALIZABLE == 0
            || flags & SC_ENUM != 0 && field_count != 0
        {
            return Err(self.error(format!("class {name:?} has invalid flags 0x{flags:02X}")));
        }
        if field_count > self.limits.max_fields_per_class {
            return Err(self.error(format!(
                "class {name:?} declares {field_count} fields, limit is {}",
                self.limits.max_fields_per_class
            )));
        }
        let mut fields = Vec::with_capacity(field_count);
        for _ in 0..field_count {
            let type_code = self.u8()?;
            if !matches!(
                type_code,
                b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'L' | b'S' | b'Z' | b'['
            ) {
                return Err(self.error(format!("invalid field type code 0x{type_code:02X}")));
            }
            let field_name = self.utf()?;
            let class_name = if matches!(type_code, b'L' | b'[') {
                let value = self.value(depth + 1)?;
                Some(self.resolve_string(&value)?.to_owned())
            } else {
                None
            };
            fields.push(JavaFieldDesc {
                type_code,
                name: field_name,
                class_name,
            });
        }
        let annotations = self.annotations(depth + 1)?;
        let super_desc = match self.value(depth + 1)? {
            JavaValue::Null => None,
            JavaValue::Handle(handle) => {
                if !matches!(self.handles.get(handle), Some(JavaNode::ClassDesc(_))) {
                    return Err(self.error("superclass reference isn't a class descriptor"));
                }
                Some(handle)
            }
            _ => return Err(self.error("superclass descriptor isn't an object value")),
        };
        self.handles[handle] = JavaNode::ClassDesc(JavaClassDesc {
            name,
            serial_version_uid,
            flags,
            fields,
            annotations,
            super_desc,
        });
        Ok(JavaValue::Handle(handle))
    }

    fn object(&mut self, depth: usize) -> Result<JavaValue, Sh3dError> {
        let class_desc = self.descriptor_value(depth + 1)?;
        let handle = self.reserve()?;
        let mut hierarchy = Vec::new();
        self.class_hierarchy(class_desc, &mut hierarchy)?;
        let mut data = Vec::with_capacity(hierarchy.len());
        for class_desc in hierarchy {
            let desc = self.class_descriptor_clone(class_desc)?;
            if desc.flags & SC_SERIALIZABLE != 0 {
                let mut fields = BTreeMap::new();
                for field in &desc.fields {
                    fields.insert(
                        field.name.clone(),
                        self.field_value(field.type_code, depth + 1)?,
                    );
                }
                let annotations = if desc.flags & SC_WRITE_METHOD != 0 {
                    self.annotations(depth + 1)?
                } else {
                    Vec::new()
                };
                data.push(JavaClassData {
                    class_desc,
                    fields,
                    annotations,
                });
            } else if desc.flags & SC_EXTERNALIZABLE != 0 {
                if desc.flags & SC_BLOCK_DATA == 0 {
                    return Err(self.error(format!(
                        "old unframed Externalizable class {:?} isn't supported",
                        desc.name
                    )));
                }
                data.push(JavaClassData {
                    class_desc,
                    fields: BTreeMap::new(),
                    annotations: self.annotations(depth + 1)?,
                });
            }
        }
        self.handles[handle] = JavaNode::Object { class_desc, data };
        Ok(JavaValue::Handle(handle))
    }

    fn array(&mut self, depth: usize) -> Result<JavaValue, Sh3dError> {
        let class_desc = self.descriptor_value(depth + 1)?;
        let class_name = self.class_descriptor_clone(class_desc)?.name;
        let handle = self.reserve()?;
        let length = self.length_i32("array", self.limits.max_array_length)?;
        let values = match class_name.as_bytes().get(1).copied() {
            Some(b'B') => {
                JavaArray::Byte((0..length).map(|_| self.i8()).collect::<Result<_, _>>()?)
            }
            Some(b'C') => {
                JavaArray::Char((0..length).map(|_| self.u16()).collect::<Result<_, _>>()?)
            }
            Some(b'D') => {
                JavaArray::Double((0..length).map(|_| self.f64()).collect::<Result<_, _>>()?)
            }
            Some(b'F') => {
                JavaArray::Float((0..length).map(|_| self.f32()).collect::<Result<_, _>>()?)
            }
            Some(b'I') => {
                JavaArray::Int((0..length).map(|_| self.i32()).collect::<Result<_, _>>()?)
            }
            Some(b'J') => {
                JavaArray::Long((0..length).map(|_| self.i64()).collect::<Result<_, _>>()?)
            }
            Some(b'S') => {
                JavaArray::Short((0..length).map(|_| self.i16()).collect::<Result<_, _>>()?)
            }
            Some(b'Z') => JavaArray::Boolean(
                (0..length)
                    .map(|_| self.boolean())
                    .collect::<Result<_, _>>()?,
            ),
            Some(b'L' | b'[') => JavaArray::Object(
                (0..length)
                    .map(|_| self.value(depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            _ => return Err(self.error(format!("invalid array class name {class_name:?}"))),
        };
        self.handles[handle] = JavaNode::Array { class_desc, values };
        Ok(JavaValue::Handle(handle))
    }

    fn enumeration(&mut self, depth: usize) -> Result<JavaValue, Sh3dError> {
        let class_desc = self.descriptor_value(depth + 1)?;
        let handle = self.reserve()?;
        let name = self.value(depth + 1)?;
        let constant = self.resolve_string(&name)?.to_owned();
        self.handles[handle] = JavaNode::Enum {
            class_desc,
            constant,
        };
        Ok(JavaValue::Handle(handle))
    }

    fn class(&mut self, depth: usize) -> Result<JavaValue, Sh3dError> {
        let class_desc = self.descriptor_value(depth + 1)?;
        let handle = self.reserve()?;
        self.handles[handle] = JavaNode::Class { class_desc };
        Ok(JavaValue::Handle(handle))
    }

    fn string(&mut self, long: bool) -> Result<JavaValue, Sh3dError> {
        let length = if long {
            let value = self.u64()?;
            usize::try_from(value).map_err(|_| self.error("string length doesn't fit usize"))?
        } else {
            usize::from(self.u16()?)
        };
        if length > self.limits.max_string_bytes {
            return Err(self.error(format!(
                "string has {length} bytes, limit is {}",
                self.limits.max_string_bytes
            )));
        }
        let bytes = self.bytes(length)?;
        let value = decode_modified_utf8(bytes).map_err(|message| self.error(message))?;
        let handle = self.reserve()?;
        self.handles[handle] = JavaNode::String(value);
        Ok(JavaValue::Handle(handle))
    }

    fn descriptor_value(&mut self, depth: usize) -> Result<usize, Sh3dError> {
        match self.value(depth)? {
            JavaValue::Handle(handle)
                if matches!(self.handles.get(handle), Some(JavaNode::ClassDesc(_))) =>
            {
                Ok(handle)
            }
            _ => Err(self.error("expected a non-null class descriptor")),
        }
    }

    fn class_hierarchy(
        &self,
        class_desc: usize,
        hierarchy: &mut Vec<usize>,
    ) -> Result<(), Sh3dError> {
        let desc = self.class_desc_ref(class_desc)?;
        if let Some(super_desc) = desc.super_desc {
            self.class_hierarchy(super_desc, hierarchy)?;
        }
        hierarchy.push(class_desc);
        Ok(())
    }

    fn class_descriptor_clone(&self, handle: usize) -> Result<JavaClassDesc, Sh3dError> {
        self.class_desc_ref(handle).cloned()
    }

    fn class_desc_ref(&self, handle: usize) -> Result<&JavaClassDesc, Sh3dError> {
        match self.handles.get(handle) {
            Some(JavaNode::ClassDesc(desc)) => Ok(desc),
            _ => Err(self.error(format!("handle {handle} isn't a class descriptor"))),
        }
    }

    fn field_value(&mut self, type_code: u8, depth: usize) -> Result<JavaValue, Sh3dError> {
        match type_code {
            b'B' => self.i8().map(JavaValue::Byte),
            b'C' => self.u16().map(JavaValue::Char),
            b'D' => self.f64().map(JavaValue::Double),
            b'F' => self.f32().map(JavaValue::Float),
            b'I' => self.i32().map(JavaValue::Int),
            b'J' => self.i64().map(JavaValue::Long),
            b'S' => self.i16().map(JavaValue::Short),
            b'Z' => self.boolean().map(JavaValue::Boolean),
            b'L' | b'[' => self.value(depth),
            _ => Err(self.error(format!("unsupported field type code 0x{type_code:02X}"))),
        }
    }

    fn annotations(&mut self, depth: usize) -> Result<Vec<JavaAnnotation>, Sh3dError> {
        let mut annotations = Vec::new();
        loop {
            match self.content(depth)? {
                Content::End => return Ok(annotations),
                content => {
                    if annotations.len() >= self.limits.max_annotations {
                        return Err(self.error(format!(
                            "annotation count exceeds limit {}",
                            self.limits.max_annotations
                        )));
                    }
                    match content {
                        Content::Block(bytes) => annotations.push(JavaAnnotation::Block(bytes)),
                        Content::Value(value) => annotations.push(JavaAnnotation::Value(value)),
                        Content::End => unreachable!(),
                    }
                }
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<JavaValue, Sh3dError> {
        match self.content(depth)? {
            Content::Value(value) => Ok(value),
            Content::Block(_) => {
                Err(self.error("block data appeared where an object was expected"))
            }
            Content::End => Err(self.error("end block appeared where an object was expected")),
        }
    }

    fn resolve_string<'a>(&'a self, value: &'a JavaValue) -> Result<&'a str, Sh3dError> {
        let JavaValue::Handle(handle) = value else {
            return Err(self.error("expected string object"));
        };
        match self.handles.get(*handle) {
            Some(JavaNode::String(value)) => Ok(value),
            _ => Err(self.error("handle doesn't reference a string")),
        }
    }

    fn reserve(&mut self) -> Result<usize, Sh3dError> {
        if self.handles.len() >= self.limits.max_handles {
            return Err(self.error(format!(
                "handle count exceeds limit {}",
                self.limits.max_handles
            )));
        }
        let handle = self.handles.len();
        self.handles.push(JavaNode::Pending);
        Ok(handle)
    }

    fn check_depth(&self, depth: usize) -> Result<(), Sh3dError> {
        if depth > self.limits.max_depth {
            Err(self.error(format!(
                "nesting depth exceeds limit {}",
                self.limits.max_depth
            )))
        } else {
            Ok(())
        }
    }

    fn block(&mut self, length: usize) -> Result<Vec<u8>, Sh3dError> {
        if length > self.limits.max_block_bytes {
            return Err(self.error(format!(
                "block has {length} bytes, limit is {}",
                self.limits.max_block_bytes
            )));
        }
        Ok(self.bytes(length)?.to_vec())
    }

    fn length_u32(&mut self, kind: &str, limit: usize) -> Result<usize, Sh3dError> {
        let value = usize::try_from(self.u32()?)
            .map_err(|_| self.error(format!("{kind} length doesn't fit usize")))?;
        if value > limit {
            Err(self.error(format!("{kind} length {value} exceeds limit {limit}")))
        } else {
            Ok(value)
        }
    }

    fn length_i32(&mut self, kind: &str, limit: usize) -> Result<usize, Sh3dError> {
        let value = self.i32()?;
        let value = usize::try_from(value)
            .map_err(|_| self.error(format!("negative {kind} length {value}")))?;
        if value > limit {
            Err(self.error(format!("{kind} length {value} exceeds limit {limit}")))
        } else {
            Ok(value)
        }
    }

    fn bytes(&mut self, length: usize) -> Result<&[u8], Sh3dError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or_else(|| self.error("offset overflow"))?;
        let bytes = self
            .input
            .get(self.offset..end)
            .ok_or_else(|| self.error(format!("truncated stream: need {length} more bytes")))?;
        self.offset = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, Sh3dError> {
        Ok(self.bytes(1)?[0])
    }

    fn i8(&mut self) -> Result<i8, Sh3dError> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, Sh3dError> {
        Ok(u16::from_be_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn i16(&mut self) -> Result<i16, Sh3dError> {
        Ok(i16::from_be_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, Sh3dError> {
        Ok(u32::from_be_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, Sh3dError> {
        Ok(i32::from_be_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, Sh3dError> {
        Ok(u64::from_be_bytes(self.bytes(8)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, Sh3dError> {
        Ok(i64::from_be_bytes(self.bytes(8)?.try_into().unwrap()))
    }

    fn f32(&mut self) -> Result<f32, Sh3dError> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn f64(&mut self) -> Result<f64, Sh3dError> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn boolean(&mut self) -> Result<bool, Sh3dError> {
        Ok(self.u8()? != 0)
    }

    fn utf(&mut self) -> Result<String, Sh3dError> {
        let length = usize::from(self.u16()?);
        if length > self.limits.max_string_bytes {
            return Err(self.error(format!(
                "UTF value has {length} bytes, limit is {}",
                self.limits.max_string_bytes
            )));
        }
        let bytes = self.bytes(length)?;
        decode_modified_utf8(bytes).map_err(|message| self.error(message))
    }

    fn error(&self, message: impl Into<String>) -> Sh3dError {
        Sh3dError::JavaSerialization(format!("at byte {}: {}", self.offset, message.into()))
    }
}

enum Content {
    Value(JavaValue),
    Block(Vec<u8>),
    End,
}

impl Content {
    fn into_value(self) -> Option<JavaValue> {
        match self {
            Self::Value(value) => Some(value),
            _ => None,
        }
    }
}

fn encode_modified_utf8(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(value.len());
    for code_unit in value.encode_utf16() {
        match code_unit {
            0x0001..=0x007F => bytes.push(code_unit as u8),
            0x0000..=0x07FF => {
                bytes.push((0xC0 | (code_unit >> 6)) as u8);
                bytes.push((0x80 | (code_unit & 0x3F)) as u8);
            }
            _ => {
                bytes.push((0xE0 | (code_unit >> 12)) as u8);
                bytes.push((0x80 | ((code_unit >> 6) & 0x3F)) as u8);
                bytes.push((0x80 | (code_unit & 0x3F)) as u8);
            }
        }
    }
    bytes
}

fn decode_modified_utf8(bytes: &[u8]) -> Result<String, &'static str> {
    let mut code_units = Vec::with_capacity(bytes.len());
    let mut offset = 0;
    while offset < bytes.len() {
        let first = bytes[offset];
        match first {
            0x01..=0x7F => {
                code_units.push(u16::from(first));
                offset += 1;
            }
            0xC0..=0xDF => {
                let second = *bytes.get(offset + 1).ok_or("truncated modified UTF-8")?;
                if second & 0xC0 != 0x80 {
                    return Err("invalid modified UTF-8 continuation byte");
                }
                let value = (u16::from(first & 0x1F) << 6) | u16::from(second & 0x3F);
                if value != 0 && value < 0x80 {
                    return Err("overlong modified UTF-8 sequence");
                }
                code_units.push(value);
                offset += 2;
            }
            0xE0..=0xEF => {
                let second = *bytes.get(offset + 1).ok_or("truncated modified UTF-8")?;
                let third = *bytes.get(offset + 2).ok_or("truncated modified UTF-8")?;
                if second & 0xC0 != 0x80 || third & 0xC0 != 0x80 {
                    return Err("invalid modified UTF-8 continuation byte");
                }
                let value = (u16::from(first & 0x0F) << 12)
                    | (u16::from(second & 0x3F) << 6)
                    | u16::from(third & 0x3F);
                if value < 0x800 {
                    return Err("overlong modified UTF-8 sequence");
                }
                code_units.push(value);
                offset += 3;
            }
            _ => return Err("invalid modified UTF-8 leading byte"),
        }
    }
    String::from_utf16(&code_units).map_err(|_| "unpaired surrogate in modified UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Read;
    use std::path::Path;
    use std::process::Command;
    use zip::ZipArchive;

    #[test]
    fn strings_references_and_modified_utf8_decode() {
        let bytes = [
            0xAC, 0xED, 0x00, 0x05, TC_STRING, 0x00, 0x09, b'a', 0xC0, 0x80, 0xED, 0xA0, 0xBD,
            0xED, 0xB8, 0x80,
        ];
        let stream = decode_java_stream(&bytes, JavaStreamLimits::default()).unwrap();
        assert_eq!(stream.string(&stream.root), Some("a\0😀"));
    }

    #[test]
    fn modified_utf8_encoder_matches_java_code_units() {
        let value = "a\0¢€😀";
        let encoded = encode_modified_utf8(value);
        assert_eq!(
            encoded,
            [
                b'a', 0xC0, 0x80, 0xC2, 0xA2, 0xE2, 0x82, 0xAC, 0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80,
            ]
        );
        assert_eq!(decode_modified_utf8(&encoded).unwrap(), value);

        let stream = JavaStream {
            root: JavaValue::Handle(0),
            handles: vec![JavaNode::String(value.to_owned())],
        };
        let bytes = encode_java_stream(&stream, JavaStreamLimits::default()).unwrap();
        let decoded = decode_java_stream(&bytes, JavaStreamLimits::default()).unwrap();
        assert_eq!(decoded.string(&decoded.root), Some(value));
    }

    #[test]
    fn truncated_and_resource_limited_streams_are_rejected() {
        assert!(decode_java_stream(&[0xAC, 0xED, 0x00], JavaStreamLimits::default()).is_err());
        let string = [
            0xAC, 0xED, 0x00, 0x05, TC_STRING, 0x00, 0x04, b't', b'e', b's', b't',
        ];
        assert!(
            decode_java_stream(
                &string,
                JavaStreamLimits {
                    max_input_bytes: string.len() - 1,
                    ..JavaStreamLimits::default()
                }
            )
            .is_err()
        );
        assert!(
            decode_java_stream(
                &string,
                JavaStreamLimits {
                    max_string_bytes: 3,
                    ..JavaStreamLimits::default()
                }
            )
            .is_err()
        );
        assert!(
            decode_java_stream(
                &string,
                JavaStreamLimits {
                    max_handles: 0,
                    ..JavaStreamLimits::default()
                }
            )
            .is_err()
        );
        let block = [
            0xAC,
            0xED,
            0x00,
            0x05,
            TC_BLOCKDATALONG,
            0,
            0,
            0,
            4,
            1,
            2,
            3,
            4,
        ];
        assert!(
            decode_java_stream(
                &block,
                JavaStreamLimits {
                    max_block_bytes: 3,
                    ..JavaStreamLimits::default()
                }
            )
            .is_err()
        );
        let class_with_annotation = [
            0xAC,
            0xED,
            0x00,
            0x05,
            TC_CLASSDESC,
            0,
            1,
            b'X',
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            1,
            SC_SERIALIZABLE,
            0,
            0,
            TC_BLOCKDATA,
            0,
            TC_ENDBLOCKDATA,
            TC_NULL,
        ];
        assert!(
            decode_java_stream(
                &class_with_annotation,
                JavaStreamLimits {
                    max_annotations: 0,
                    ..JavaStreamLimits::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn invalid_and_forward_reference_handles_are_rejected() {
        let stream = [0xAC, 0xED, 0x00, 0x05, TC_REFERENCE, 0x00, 0x7E, 0x00, 0x00];
        assert!(decode_java_stream(&stream, JavaStreamLimits::default()).is_err());
    }

    #[test]
    fn official_home1_binary_graph_decodes_with_cycles_and_custom_data() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let path = workspace_root.join(
            "sweethome3d-code-r9047-trunk/SweetHome3D/test/com/eteks/sweethome3d/junit/resources/home1.sh3d",
        );
        let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        archive
            .by_name("Home")
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let stream = decode_java_stream(&bytes, JavaStreamLimits::default()).unwrap();
        let JavaValue::Handle(root) = stream.root else {
            panic!("home root isn't an object handle");
        };
        let JavaNode::Object { class_desc, .. } = stream.node(root).unwrap() else {
            panic!("home root isn't an object");
        };
        assert_eq!(
            stream.class_desc(*class_desc).unwrap().name,
            "com.eteks.sweethome3d.model.Home"
        );
        let home_desc = stream.class_desc(*class_desc).unwrap();
        assert_eq!(home_desc.serial_version_uid, 1);
        let print_desc = stream.handles.iter().find_map(|node| match node {
            JavaNode::ClassDesc(desc) if desc.name == "com.eteks.sweethome3d.model.HomePrint" => {
                Some(desc)
            }
            _ => None,
        });
        assert_eq!(
            print_desc.unwrap().serial_version_uid,
            -2_868_070_768_300_325_498
        );

        let home_data = match stream.node(root).unwrap() {
            JavaNode::Object { data, .. } => data,
            _ => unreachable!(),
        };
        let walls = home_data
            .iter()
            .find_map(|data| data.fields.get("walls"))
            .and_then(|value| match value {
                JavaValue::Handle(handle) => Some(*handle),
                _ => None,
            })
            .unwrap();
        let wall_handles = match stream.node(walls).unwrap() {
            JavaNode::Object { data, .. } => data
                .iter()
                .flat_map(|data| &data.annotations)
                .filter_map(|annotation| match annotation {
                    JavaAnnotation::Value(JavaValue::Handle(handle))
                        if matches!(stream.node(*handle), Ok(JavaNode::Object { .. })) =>
                    {
                        Some(*handle)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>(),
            _ => panic!("Home.walls isn't an ArrayList object"),
        };
        assert_eq!(wall_handles.len(), 7);
        let links = |wall: usize| {
            let JavaNode::Object { data, .. } = stream.node(wall).unwrap() else {
                return Vec::new();
            };
            data.iter()
                .flat_map(|data| ["wallAtStart", "wallAtEnd"].map(|field| data.fields.get(field)))
                .filter_map(|value| match value {
                    Some(JavaValue::Handle(link)) if wall_handles.contains(link) => Some(*link),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(wall_handles.iter().any(|wall| {
            links(*wall)
                .iter()
                .any(|linked_wall| links(*linked_wall).contains(wall))
        }));
        assert!(
            stream.handles.len() > 100,
            "decoded {} handles",
            stream.handles.len()
        );

        let (expected_home, expected_report) = crate::legacy::project_legacy_home(&stream).unwrap();
        let encoded = encode_java_stream(&stream, JavaStreamLimits::default()).unwrap();
        assert!(encoded.starts_with(&[0xAC, 0xED, 0x00, 0x05]));
        let rewritten = decode_java_stream(&encoded, JavaStreamLimits::default()).unwrap();
        let (actual_home, actual_report) = crate::legacy::project_legacy_home(&rewritten).unwrap();
        assert_eq!(actual_home, expected_home);
        assert_eq!(actual_report, expected_report);

        let java = workspace_root.join(".tools/jdk8u502-b07/bin/java.exe");
        let javac = workspace_root.join(".tools/jdk8u502-b07/bin/javac.exe");
        let sweet_home_jar = workspace_root
            .join("sweethome3d-code-r9047-trunk/SweetHome3D/install/SweetHome3D-7.5.jar");
        if java.exists() && javac.exists() && sweet_home_jar.exists() {
            let directory = tempfile::tempdir().unwrap();
            let rewritten_path = directory.path().join("Home");
            std::fs::write(&rewritten_path, encoded).unwrap();
            let oracle =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/OpenSerializedHome.java");
            let compile = Command::new(javac)
                .arg("-cp")
                .arg(&sweet_home_jar)
                .arg("-d")
                .arg(directory.path())
                .arg(oracle)
                .output()
                .unwrap();
            assert!(
                compile.status.success(),
                "javac failed: {}",
                String::from_utf8_lossy(&compile.stderr)
            );
            let class_path = format!(
                "{};{}",
                sweet_home_jar.display(),
                directory.path().display()
            );
            let opened = Command::new(java)
                .arg("-cp")
                .arg(class_path)
                .arg("sh3d.io.tests.OpenSerializedHome")
                .arg(rewritten_path)
                .output()
                .unwrap();
            assert!(
                opened.status.success(),
                "Java ObjectInputStream failed: {}",
                String::from_utf8_lossy(&opened.stderr)
            );
            assert_eq!(String::from_utf8_lossy(&opened.stdout).trim(), "7200:7:7");
        }
    }
}
