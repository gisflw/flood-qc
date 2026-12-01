use std::path::Path;

use rust_hdf5::{ByteOrder, DatatypeMessage, H5Attribute, H5Dataset, H5File, H5Type};
use serde_json::Value;

use super::{StoreError, attributes, format_error, references::DimensionReferences};

const DIMENSION_ONLY: &str = "This is a netCDF dimension but not a netCDF variable.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::store) enum DataType {
    U8,
    I32,
    I64,
    F32,
    F64,
}

impl DataType {
    fn datatype(self) -> DatatypeMessage {
        match self {
            Self::U8 => u8::hdf5_type(),
            Self::I32 => i32::hdf5_type(),
            Self::I64 => i64::hdf5_type(),
            Self::F32 => f32::hdf5_type(),
            Self::F64 => f64::hdf5_type(),
        }
    }

    fn of(dataset: &H5Dataset) -> Result<Self, StoreError> {
        let datatype = dataset.datatype()?;
        [Self::U8, Self::I32, Self::I64, Self::F32, Self::F64]
            .into_iter()
            .find(|kind| matches_type(&datatype, kind.datatype()))
            .ok_or_else(|| schema(format!("unsupported array type {datatype}")))
    }
}

pub(in crate::store) fn matches_type(actual: &DatatypeMessage, expected: DatatypeMessage) -> bool {
    let mut actual = actual.clone();
    match &mut actual {
        DatatypeMessage::FixedPoint { byte_order, .. }
        | DatatypeMessage::FloatingPoint { byte_order, .. } => {
            *byte_order = ByteOrder::LittleEndian;
        }
        _ => {}
    }
    actual == expected
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::store) struct Dimension {
    pub name: String,
    pub size: usize,
    coordinate: bool,
}

impl Dimension {
    pub(in crate::store) fn new(name: &str, size: usize, coordinate: bool) -> Self {
        Self {
            name: name.into(),
            size,
            coordinate,
        }
    }
}

pub(in crate::store) struct ArrayDefinition {
    pub name: String,
    pub data_type: DataType,
    pub dimensions: Vec<Dimension>,
    pub attributes: Value,
    pub bytes: Vec<u8>,
}

pub(in crate::store) struct Group {
    pub dimensions: Vec<Dimension>,
    pub arrays: Vec<ArrayDefinition>,
    pub attributes: Value,
}

impl Group {
    pub(in crate::store) fn new() -> Self {
        Self {
            dimensions: vec![],
            arrays: vec![],
            attributes: attributes(vec![]),
        }
    }
}

pub(in crate::store) fn new_file(path: &Path) -> Result<H5File, StoreError> {
    // Canonical object identity is independent of wall-clock write time.
    H5File::options()
        .track_times(false)
        .create(path)
        .map_err(format_error)
}

pub(in crate::store) fn put_text(
    name: &str,
    value: &str,
    write: impl FnOnce(&str, DatatypeMessage, Vec<u8>) -> rust_hdf5::Result<()>,
) -> Result<(), StoreError> {
    let mut bytes = value.as_bytes().to_vec();
    // NetCDF text attributes are fixed strings. An empty attribute still needs a
    // carrier byte in HDF5.
    let size = u32::try_from(bytes.len().max(1)).map_err(format_error)?;
    if bytes.is_empty() {
        bytes.push(0);
    }
    write(
        name,
        DatatypeMessage::FixedString {
            size,
            padding: 1,
            charset: 1,
        },
        bytes,
    )?;
    Ok(())
}

fn put_attributes(
    attrs: Value,
    mut write: impl FnMut(&str, DatatypeMessage, Vec<u8>) -> rust_hdf5::Result<()>,
) -> Result<(), StoreError> {
    let Value::Object(attrs) = attrs else {
        return Err(schema("invalid attribute map"));
    };
    for (name, value) in attrs {
        match value {
            Value::String(value) => put_text(&name, &value, &mut write)?,
            Value::Number(value) => {
                // Match the existing NetCDF scalar types without converting
                // integer attributes through double precision.
                if let Some(value) = value.as_i64() {
                    write(&name, i64::hdf5_type(), value.to_le_bytes().to_vec())?;
                } else if let Some(value) = value.as_u64() {
                    write(&name, u64::hdf5_type(), value.to_le_bytes().to_vec())?;
                } else if let Some(value) = value.as_f64() {
                    write(&name, f64::hdf5_type(), value.to_le_bytes().to_vec())?;
                } else {
                    return Err(schema(format!("invalid numeric attribute {name}")));
                }
            }
            _ => return Err(schema(format!("unsupported attribute {name}"))),
        }
    }
    Ok(())
}

pub(in crate::store) fn mark_scale(
    scale: &H5Dataset,
    id: usize,
    coordinate_name: Option<&str>,
    size: usize,
) -> Result<(), StoreError> {
    let dimension_name;
    let name = match coordinate_name {
        Some(name) => name,
        None => {
            dimension_name = format!("{DIMENSION_ONLY} {size}");
            &dimension_name
        }
    };
    scale.set_scale(Some(name))?;
    scale
        .new_attr::<i32>()
        .create("_Netcdf4Dimid")?
        .write_numeric(&i32::try_from(id).map_err(format_error)?)?;
    Ok(())
}

pub(in crate::store) fn attach_dimensions(
    dataset: &H5Dataset,
    dimensions: &[(usize, &H5Dataset)],
) -> Result<(), StoreError> {
    if !dimensions.is_empty() {
        let mut ids = Vec::with_capacity(dimensions.len());
        for (axis, (id, scale)) in dimensions.iter().enumerate() {
            dataset.attach_scale(axis, scale)?;
            ids.push(i32::try_from(*id).map_err(format_error)?);
        }
        dataset
            .new_attr::<i32>()
            .shape([ids.len()])
            .create("_Netcdf4Coordinates")?
            .write_array(&ids)?;
    }
    Ok(())
}

pub(in crate::store) fn write(root: Group, path: &Path) -> Result<(), StoreError> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.try_exists()? {
        return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
    }
    let temporary = tempfile::NamedTempFile::new_in(parent)?;
    let file = new_file(temporary.path())?;
    put_attributes(root.attributes, |name, kind, data| {
        file.set_attr_typed(name, kind, data)
    })?;
    let mut datasets = Vec::with_capacity(root.arrays.len());
    for mut array in root.arrays {
        let shape: Vec<_> = array.dimensions.iter().map(|dim| dim.size).collect();
        let datatype = array.data_type.datatype();
        // The owned canonical grids and simulation use a real numeric NaN fill
        // value. It also initializes unwritten data in independent readers.
        let fill = array
            .attributes
            .as_object_mut()
            .and_then(|attrs| attrs.remove("_FillValue"));
        let mut builder = file
            .new_dataset::<u8>()
            .shape(&shape)
            .datatype(datatype.clone());
        if let Some(ref fill) = fill {
            if array.data_type != DataType::F64 || fill.as_str() != Some("NaN") {
                return Err(schema(format!("invalid {} fill value", array.name)));
            }
            builder = builder.fill_value_bytes(&f64::NAN.to_le_bytes());
        }
        let size = shape
            .iter()
            .try_fold(datatype.element_size() as usize, |n, &dim| {
                n.checked_mul(dim)
            });
        if size != Some(array.bytes.len()) {
            return Err(schema(format!("invalid {} data length", array.name)));
        }
        let dataset = builder.create(&array.name)?;
        if fill.is_some() {
            dataset
                .new_attr::<f64>()
                .create("_FillValue")?
                .write_numeric(&f64::NAN)?;
        }
        if !array.bytes.is_empty() {
            dataset.write_raw_bytes(&array.bytes)?;
        }
        put_attributes(array.attributes, |name, kind, data| {
            dataset.set_attr_typed(name, kind, data)
        })?;
        datasets.push((array.name, array.dimensions, dataset));
    }
    let scales = root
        .dimensions
        .iter()
        .enumerate()
        .map(|(id, dim)| {
            let scale = if dim.coordinate {
                if !datasets.iter().any(|(name, dimensions, _)| {
                    name == &dim.name && dimensions.as_slice() == std::slice::from_ref(dim)
                }) {
                    return Err(schema(format!("missing coordinate {}", dim.name)));
                }
                file.dataset_writer(&dim.name)?
            } else {
                file.new_dataset::<i32>()
                    .shape([dim.size])
                    .create(&dim.name)?
            };
            mark_scale(
                &scale,
                id,
                dim.coordinate.then_some(dim.name.as_str()),
                dim.size,
            )?;
            Ok(scale)
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    for (name, dimensions, dataset) in &datasets {
        if root
            .dimensions
            .iter()
            .any(|d| d.coordinate && &d.name == name)
        {
            continue;
        }
        let attachments = dimensions
            .iter()
            .map(|dim| {
                let id = root
                    .dimensions
                    .iter()
                    .position(|d| d == dim)
                    .ok_or_else(|| schema(format!("missing dimension {}", dim.name)))?;
                Ok((id, &scales[id]))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        attach_dimensions(dataset, &attachments)?;
    }
    file.close()?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| error.error)?;
    Ok(())
}

pub(in crate::store) struct Dataset {
    file: H5File,
    pub attributes: Value,
    pub dimensions: Vec<Dimension>,
    scale_ids: Vec<Option<i32>>,
    scale_addresses: Vec<u64>,
    references: DimensionReferences,
}

pub(in crate::store) struct Array {
    pub handle: H5Dataset,
    pub data_type: DataType,
    pub dimensions: Vec<Dimension>,
    pub attributes: Value,
}

impl Array {
    pub(in crate::store) fn read(&self) -> Result<Vec<u8>, StoreError> {
        if self.handle.datatype()? == self.data_type.datatype() {
            return Ok(self.handle.read_raw_bytes()?);
        }
        // Use the dependency's typed conversion for other stored byte orders.
        let bytes = match self.data_type {
            DataType::U8 => self.handle.read_numeric_as::<u8>()?,
            DataType::I32 => self
                .handle
                .read_numeric_as::<i32>()?
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect(),
            DataType::I64 => self
                .handle
                .read_numeric_as::<i64>()?
                .into_iter()
                .flat_map(i64::to_le_bytes)
                .collect(),
            DataType::F32 => self
                .handle
                .read_numeric_as::<f32>()?
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect(),
            DataType::F64 => self
                .handle
                .read_numeric_as::<f64>()?
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect(),
        };
        Ok(bytes)
    }

    pub(in crate::store) fn valid_nan_fill(&self) -> Result<bool, StoreError> {
        Ok(scalar_attr::<f64>(&self.handle.attr("_FillValue")?)?.is_nan())
    }
}

impl Dataset {
    pub(in crate::store) fn attr(&self, name: &str) -> Result<H5Attribute, StoreError> {
        Ok(self.file.attr(name)?)
    }

    pub(in crate::store) fn optional_attr(
        &self,
        name: &str,
    ) -> Result<Option<H5Attribute>, StoreError> {
        present(self.file.attr(name))
    }

    pub(in crate::store) fn contains(&self, name: &str) -> bool {
        self.file
            .dataset_names()
            .iter()
            .any(|candidate| candidate == name)
    }

    pub(in crate::store) fn open(path: &Path) -> Result<Self, StoreError> {
        let (file, references) = DimensionReferences::open(path)?;
        let attributes = read_attributes(file.attr_names()?, |name| file.attr(name))?;
        let mut dimensions = vec![];
        let mut scale_ids = vec![];
        let mut scale_addresses = vec![];
        for name in file.root_group().dataset_names()? {
            let scale = file.dataset(&name)?;
            if let Some(attr) = optional_attr(&scale, "CLASS")?
                && attr.read_string()? == "DIMENSION_SCALE"
            {
                let [size] = scale
                    .shape()
                    .try_into()
                    .map_err(|_| schema(format!("invalid dimension scale {name}")))?;
                let scale_name = scale.attr("NAME")?.read_string()?;
                let coordinate = !scale_name.starts_with(DIMENSION_ONLY);
                let id = optional_attr(&scale, "_Netcdf4Dimid")?
                    .map(|attr| scalar_attr::<i32>(&attr))
                    .transpose()?;
                if coordinate && scale_name != name
                    || id.is_some_and(|id| id < 0 || scale_ids.contains(&Some(id)))
                    || scale.is_null()
                {
                    return Err(schema(format!("invalid dimension scale {name}")));
                }
                scale_addresses.push(references.address(&name)?);
                dimensions.push(Dimension::new(&name, size, coordinate));
                scale_ids.push(id);
            }
        }
        Ok(Self {
            file,
            attributes,
            dimensions,
            scale_ids,
            scale_addresses,
            references,
        })
    }

    pub(in crate::store) fn array(&self, name: &str) -> Result<Array, StoreError> {
        self.references.address(name)?;
        let handle = self.file.dataset(name)?;
        if handle.storage_layout()? == rust_hdf5::StorageLayout::Virtual
            || !handle.external_files()?.is_empty()
        {
            return Err(schema(format!(
                "NetCDF dataset {name} data must be stored in the file"
            )));
        }
        let shape = handle.shape();
        let data_type = DataType::of(&handle)?;
        if handle.is_null() {
            return Err(schema(format!("invalid null array {name}")));
        }
        let dimensions = if let Some(dim) = self.dimensions.iter().find(|dim| dim.name == name) {
            if !dim.coordinate || shape != [dim.size] {
                return Err(schema(format!("invalid coordinate array {name}")));
            }
            vec![dim.clone()]
        } else if shape.is_empty() {
            vec![]
        } else {
            self.array_dimensions(&handle, name, &shape)?
        };
        let attributes = read_attributes(handle.attr_names()?, |name| handle.attr(name))?;
        Ok(Array {
            handle,
            data_type,
            dimensions,
            attributes,
        })
    }

    fn array_dimensions(
        &self,
        handle: &H5Dataset,
        name: &str,
        shape: &[usize],
    ) -> Result<Vec<Dimension>, StoreError> {
        let targets = self
            .references
            .targets(&handle.attr("DIMENSION_LIST")?, shape.len())?;
        let ids = optional_attr(handle, "_Netcdf4Coordinates")?
            .map(|attr| {
                if !matches_type(&attr.datatype()?, i32::hdf5_type()) {
                    return Err(schema(format!("invalid {name} dimension IDs")));
                }
                Ok(attr.read_numeric_as::<i32>()?)
            })
            .transpose()?;
        if ids.as_ref().is_some_and(|ids| ids.len() != shape.len()) {
            return Err(schema(format!("invalid {name} dimension count")));
        }
        targets
            .iter()
            .zip(shape)
            .enumerate()
            .map(|(axis, (&address, &size))| {
                let index = self
                    .scale_addresses
                    .iter()
                    .position(|&scale| scale == address)
                    .ok_or_else(|| schema(format!("invalid {name} dimension reference")))?;
                let dim = &self.dimensions[index];
                if dim.size != size
                    || ids
                        .as_ref()
                        .is_some_and(|ids| self.scale_ids[index] != Some(ids[axis]))
                {
                    return Err(schema(format!("invalid {name} dimension {}", dim.name)));
                }
                Ok(dim.clone())
            })
            .collect()
    }
}

fn optional_attr(dataset: &H5Dataset, name: &str) -> Result<Option<H5Attribute>, StoreError> {
    present(dataset.attr(name))
}

fn present(result: rust_hdf5::Result<H5Attribute>) -> Result<Option<H5Attribute>, StoreError> {
    match result {
        Ok(attribute) => Ok(Some(attribute)),
        Err(rust_hdf5::Hdf5Error::NotFound(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(in crate::store) fn scalar_attr<T: H5Type + rust_hdf5::ReadNumeric>(
    attr: &H5Attribute,
) -> Result<T, StoreError> {
    if matches_type(&attr.datatype()?, T::hdf5_type())
        && let [value] = attr.read_numeric_as::<T>()?.as_slice()
    {
        return Ok(*value);
    }
    Err(schema(format!(
        "invalid attribute type or size: {}",
        attr.name()
    )))
}

fn read_attributes(
    names: Vec<String>,
    read: impl Fn(&str) -> rust_hdf5::Result<H5Attribute>,
) -> Result<Value, StoreError> {
    let mut values = serde_json::Map::new();
    for name in names {
        if matches!(
            name.as_str(),
            "CLASS"
                | "NAME"
                | "DIMENSION_LIST"
                | "REFERENCE_LIST"
                | "_Netcdf4Coordinates"
                | "_Netcdf4Dimid"
                | "_FillValue"
        ) {
            continue;
        }
        let attr = read(&name)?;
        let value = match attr.datatype()? {
            DatatypeMessage::FixedString { size, .. }
                if attr.read_raw()?.len() == size as usize =>
            {
                Some(Value::String(attr.read_string()?))
            }
            DatatypeMessage::VarLenString { .. } => Some(Value::String(attr.read_string()?)),
            _ => None,
        };
        if let Some(value) = value {
            values.insert(name, value);
        }
    }
    Ok(Value::Object(values))
}

fn schema(message: impl Into<String>) -> StoreError {
    StoreError::Schema(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_array_length_does_not_publish() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("invalid.nc");
        let mut root = Group::new();
        root.arrays.push(ArrayDefinition {
            name: "scalar".into(),
            data_type: DataType::F64,
            dimensions: vec![],
            attributes: attributes(vec![]),
            bytes: vec![],
        });
        assert!(write(root, &destination).is_err());
        assert!(temp.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn rejects_mismatched_scale_sizes_and_ids() {
        let temp = tempfile::tempdir().unwrap();
        for scale_size in [2, 3] {
            let path = temp.path().join(format!("scale-{scale_size}.nc"));
            let file = new_file(&path).unwrap();
            let time = file.new_dataset::<i32>().shape([2]).create("time").unwrap();
            mark_scale(&time, 0, None, 2).unwrap();
            let basin = file
                .new_dataset::<i32>()
                .shape([scale_size])
                .create("basin")
                .unwrap();
            mark_scale(&basin, 1, None, scale_size).unwrap();
            let rain = file
                .new_dataset::<f64>()
                .shape([2, 2])
                .create("rain")
                .unwrap();
            // The first axis physically points to basin, with either the
            // wrong length or the right length and a different dimension ID.
            attach_dimensions(&rain, &[(0, &basin), (1, &basin)]).unwrap();
            file.close().unwrap();

            let dataset = Dataset::open(&path).unwrap();
            assert!(dataset.array("rain").is_err());
        }
    }
}
