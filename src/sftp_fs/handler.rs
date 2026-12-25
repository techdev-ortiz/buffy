//! Implementación de las operaciones SFTP (submódulo de `sftp_fs`).

use super::*;

impl Handler for LocalSftpSession {
    type Error = StatusReply;

    fn unimplemented(&self) -> Self::Error {
        StatusReply::new(StatusCode::OpUnsupported)
    }

    async fn init(&mut self, _version: u32, _extensions: HashMap<String, String>) -> SftpResult<Version> {
        Ok(Version::new())
    }

    async fn open(&mut self, id: u32, filename: String, pflags: OpenFlags, _attrs: FileAttributes) -> SftpResult<Handle> {
        let path = self.resolve(&filename);
        let read = pflags.contains(OpenFlags::READ);
        let write = pflags.contains(OpenFlags::WRITE);
        let append = pflags.contains(OpenFlags::APPEND);
        let create = pflags.contains(OpenFlags::CREATE);
        let truncate = pflags.contains(OpenFlags::TRUNCATE);
        let exclude = pflags.contains(OpenFlags::EXCLUDE);
        let mut opts = OpenOptions::new();
        opts.read(read || !write);
        if write || append || truncate || create || exclude {
            opts.write(true);
        }
        if append {
            opts.append(true);
        }
        if truncate {
            opts.truncate(true);
        }
        if exclude {
            opts.create_new(true);
        } else if create {
            opts.create(true);
        }
        let file = opts.open(&path).map_err(io_err)?;
        let handle = self.insert_handle(HandleKind::File(file));
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: String) -> SftpResult<Status> {
        self.handles.remove(&handle);
        ok_reply(id)
    }

    async fn read(&mut self, id: u32, handle: String, offset: u64, len: u32) -> SftpResult<Data> {
        let Some(HandleKind::File(file)) = self.handles.get_mut(&handle) else {
            return Err(StatusReply::new(StatusCode::Failure).with_message("handle inválido"));
        };
        let len = (len as usize).min(256 * 1024);
        file.seek(SeekFrom::Start(offset)).map_err(io_err)?;
        let mut buf = vec![0u8; len];
        let n = file.read(&mut buf).map_err(io_err)?;
        if n == 0 {
            return Err(StatusReply::new(StatusCode::Eof));
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(&mut self, id: u32, handle: String, offset: u64, data: Vec<u8>) -> SftpResult<Status> {
        let Some(HandleKind::File(file)) = self.handles.get_mut(&handle) else {
            return Err(StatusReply::new(StatusCode::Failure).with_message("handle inválido"));
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_err)?;
        file.write_all(&data).map_err(io_err)?;
        ok_reply(id)
    }

    async fn lstat(&mut self, id: u32, path: String) -> SftpResult<Attrs> {
        let local = self.resolve(&path);
        let md = fs::symlink_metadata(&local).map_err(io_err)?;
        Ok(Attrs { id, attrs: attrs_of(&md) })
    }

    async fn stat(&mut self, id: u32, path: String) -> SftpResult<Attrs> {
        let local = self.resolve(&path);
        let md = fs::metadata(&local).map_err(io_err)?;
        Ok(Attrs { id, attrs: attrs_of(&md) })
    }

    async fn fstat(&mut self, id: u32, handle: String) -> SftpResult<Attrs> {
        let md = match self.handles.get(&handle) {
            Some(HandleKind::File(f)) => f.metadata().map_err(io_err)?,
            Some(HandleKind::Dir { .. }) => {
                fs::metadata(&self.cwd).map_err(io_err)?
            }
            None => return Err(StatusReply::new(StatusCode::Failure).with_message("handle inválido")),
        };
        Ok(Attrs { id, attrs: attrs_of(&md) })
    }

    async fn setstat(&mut self, id: u32, path: String, attrs: FileAttributes) -> SftpResult<Status> {
        let local = self.resolve(&path);
        if let Some(size) = attrs.size {
            let f = OpenOptions::new().write(true).open(&local).map_err(io_err)?;
            f.set_len(size).map_err(io_err)?;
        }
        ok_reply(id)
    }

    async fn fsetstat(&mut self, id: u32, handle: String, attrs: FileAttributes) -> SftpResult<Status> {
        if let Some(size) = attrs.size {
            let Some(HandleKind::File(f)) = self.handles.get_mut(&handle) else {
                return Err(StatusReply::new(StatusCode::Failure).with_message("handle inválido"));
            };
            f.set_len(size).map_err(io_err)?;
        }
        ok_reply(id)
    }

    async fn opendir(&mut self, id: u32, path: String) -> SftpResult<Handle> {
        let local = self.resolve(&path);
        let mut entries = Vec::new();
        for entry in fs::read_dir(&local).map_err(io_err)? {
            let entry = entry.map_err(io_err)?;
            let name = entry.file_name().to_string_lossy().to_string();
            let md = match entry.metadata() {
                Ok(md) => md,
                Err(_) => continue,
            };
            entries.push(SftpFile::new(name, attrs_of(&md)));
        }
        let handle = self.insert_handle(HandleKind::Dir { entries, index: 0 });
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> SftpResult<Name> {
        let Some(HandleKind::Dir { entries, index }) = self.handles.get_mut(&handle) else {
            return Err(StatusReply::new(StatusCode::Failure).with_message("handle inválido"));
        };
        if *index >= entries.len() {
            return Err(StatusReply::new(StatusCode::Eof));
        }
        // Lote pequeño: simplifica el cliente y evita respuestas gigantes.
        let end = (*index + 64).min(entries.len());
        let files: Vec<SftpFile> = entries[*index..end].to_vec();
        *index = end;
        Ok(Name { id, files })
    }

    async fn remove(&mut self, id: u32, filename: String) -> SftpResult<Status> {
        let local = self.resolve(&filename);
        fs::remove_file(&local).map_err(io_err)?;
        ok_reply(id)
    }

    async fn mkdir(&mut self, id: u32, path: String, _attrs: FileAttributes) -> SftpResult<Status> {
        let local = self.resolve(&path);
        fs::create_dir(&local).map_err(io_err)?;
        ok_reply(id)
    }

    async fn rmdir(&mut self, id: u32, path: String) -> SftpResult<Status> {
        let local = self.resolve(&path);
        fs::remove_dir(&local).map_err(io_err)?;
        ok_reply(id)
    }

    async fn realpath(&mut self, id: u32, path: String) -> SftpResult<Name> {
        let local = self.resolve(&path);
        let resolved = fs::canonicalize(&local).unwrap_or(local);
        let text = resolved.to_string_lossy().replace('\\', "/");
        Ok(Name { id, files: vec![SftpFile::dummy(text)] })
    }

    async fn rename(&mut self, id: u32, oldpath: String, newpath: String) -> SftpResult<Status> {
        let from = self.resolve(&oldpath);
        let to = self.resolve(&newpath);
        fs::rename(&from, &to).map_err(io_err)?;
        ok_reply(id)
    }

    async fn readlink(&mut self, id: u32, path: String) -> SftpResult<Name> {
        let local = self.resolve(&path);
        let target = fs::read_link(&local).map_err(io_err)?;
        Ok(Name { id, files: vec![SftpFile::dummy(target.to_string_lossy().to_string())] })
    }
}
