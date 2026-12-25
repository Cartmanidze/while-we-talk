//! What Turbo consists of: where its two parts come from, where they lie and how much of them is here.
use crate::model_download::{remove_folder, Model, ModelFile};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Files {
    /// The app's folder `whisper`.
    pub whisper: PathBuf,
    /// The package of NVIDIA, one file. It goes as soon as the libraries are out of it.
    pub archive: Model,
    /// The libraries out of the package and their sizes. The package itself has their sums.
    pub libraries: [(&'static str, u64); 2],
    pub model: Model,
}

impl Files {
    /// Turbo and its libraries in versions that never change.
    pub fn of(whisper: PathBuf) -> Self {
        let file = |name: &str, bytes, sha256: &str| ModelFile { name: name.into(), bytes, sha256: sha256.into() };
        Self {
            whisper,
            archive: Model {
                name: format!("{LIBRARIES}.wheel"),
                files: vec![file("nvidia_cublas_cu12-12.9.2.10-py3-none-win_amd64.whl", 553_162_896, "623f43027d40d44ceadf0043f002bd25cf353e8f13ce90b9a87057019f560661")],
                sources: vec!["https://files.pythonhosted.org/packages/20/e2/fc9a0e985249d873150276d5afb02e39a66817fedbf1a385724393e505ed".into()],
            },
            libraries: [("nvidia/cublas/bin/cublas64_12.dll", 102_518_272), ("nvidia/cublas/bin/cublasLt64_12.dll", 668_673_536)],
            model: Model {
                name: "large-v3-turbo".into(),
                files: vec![
                    file("config.json", 2_263, "b0253ea6c0d3bea6b1e19e91a02acfd3b53f4467362efcb5a3e6b16c9b3a9b7e"),
                    file("preprocessor_config.json", 340, "7ccc62c6f2765af1f3b46c00c9b5894426835a05021c8b9c01eecb6dfb542711"),
                    file("tokenizer.json", 2_710_337, "297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd"),
                    file("vocabulary.json", 1_068_114, "c69260f2ab26d659b7c398f9a2b2b48ed0df16c3b47d7326782fd9cba71690c1"),
                    file("model.bin", 1_617_884_929, "e76620f83d5f5b69efd3d87e3dc180c1bd21df9fbebacfd4335e5e1efcc018da"),
                ],
                sources: vec!["https://huggingface.co/dropbox-dash/faster-whisper-large-v3-turbo/resolve/0a363e9161cbc7ed1431c9597a8ceaf0c4f78fcf".into()],
            },
        }
    }

    /// The folder of all models of the app.
    pub fn models(&self) -> PathBuf { self.whisper.join("models") }
    /// The folder the worker takes the libraries from.
    pub fn libraries_folder(&self) -> PathBuf { self.whisper.join(LIBRARIES) }
    /// Where they lie until all of them are out of the package.
    pub fn unpacking_folder(&self) -> PathBuf { self.whisper.join(format!("{LIBRARIES}.part")) }

    /// What is to be downloaded for both parts.
    pub fn total(&self) -> u64 { self.archive.total() + self.model.total() }
    /// How much the libraries take on the disk.
    pub fn unpacked(&self) -> u64 { self.libraries.iter().map(|(_, bytes)| bytes).sum() }
    /// How much of `total` is here.
    pub fn saved(&self) -> u64 {
        let archive = if self.libraries_ready() { self.archive.total() } else { self.archive.here(&self.whisper) };
        archive + self.model.here(&self.models())
    }
    /// Both libraries have their place and their sizes. Their sums were compared during the unpacking.
    pub fn libraries_ready(&self) -> bool { self.libraries_in(&self.libraries_folder()) }
    pub fn libraries_in(&self, folder: &Path) -> bool {
        self.libraries.iter().all(|(name, bytes)| folder.join(name).metadata().is_ok_and(|file| file.len() == *bytes))
    }
    pub fn model_ready(&self) -> bool { self.model.is_whole(&self.models()) }

    pub fn remove_libraries(&self) -> io::Result<()> {
        remove_all([self.libraries_folder(), self.unpacking_folder(), self.archive.ready(&self.whisper), self.archive.part(&self.whisper)])
    }
    pub fn remove_model(&self) -> io::Result<()> { remove_all([self.model.ready(&self.models()), self.model.part(&self.models())]) }
}

/// The number keeps a later version of the app from taking these libraries for its own.
const LIBRARIES: &str = "nvidia-12.9.2.10";

/// Every folder gets its try, whatever becomes of the others. Err: the first trouble.
fn remove_all<const N: usize>(folders: [PathBuf; N]) -> io::Result<()> { folders.map(|folder| remove_folder(&folder)).into_iter().collect() }

#[cfg(test)]
pub mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs;

    /// The folder `whisper` of one test. The name of the user has a space and Russian letters.
    pub struct Folder(pub PathBuf);
    impl Folder {
        pub fn new() -> Self { Self(std::env::temp_dir().join(format!("Анна Тест {:032x}", rand::random::<u128>())).join("whisper")) }
        pub fn has(&self, path: &str) -> bool { self.0.join(path).exists() }
        pub fn put(&self, path: &str, bytes: &[u8]) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        /// The names in one of its folders, in their order.
        pub fn names(&self, path: &str) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(self.0.join(path)).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }
    impl Drop for Folder { fn drop(&mut self) { let _ = fs::remove_dir_all(self.0.parent().unwrap()); } }

    /// The files of a Turbo of a few bytes, as a site gives them.
    pub const PACKAGE: (&str, [u8; 100]) = ("package.whl", [7; 100]);
    pub const CONFIG: (&str, [u8; 5]) = ("config.json", [8; 5]);
    pub const WEIGHTS: (&str, [u8; 45]) = ("model.bin", [9; 45]);

    /// The real names and a few bytes: 100 of the package, 50 of the model.
    pub fn tiny(folder: &Folder) -> Files {
        let file = |name: &str, bytes: &[u8]| ModelFile { name: name.into(), bytes: bytes.len() as u64, sha256: format!("{:x}", Sha256::digest(bytes)) };
        let mut files = Files::of(folder.0.clone());
        files.archive.files = vec![file(PACKAGE.0, &PACKAGE.1)];
        files.model.files = vec![file(CONFIG.0, &CONFIG.1), file(WEIGHTS.0, &WEIGHTS.1)];
        for (library, bytes) in files.libraries.iter_mut().zip([20, 30]) { library.1 = bytes; }
        files
    }
    /// The libraries out of the package.
    pub fn lay_libraries(files: &Files, into: &Path) {
        for (name, bytes) in &files.libraries {
            let path = into.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![1; *bytes as usize]).unwrap();
        }
    }
    /// Everything lies there as after an installation.
    pub fn lay(folder: &Folder) {
        let files = tiny(folder);
        lay_libraries(&files, &files.libraries_folder());
        folder.put("models/large-v3-turbo/config.json", &CONFIG.1);
        folder.put("models/large-v3-turbo/model.bin", &WEIGHTS.1);
    }

    #[test]
    fn turbo_is_what_the_design_names() {
        let files = Files::of("whisper".into());
        let listed = |model: &Model| model.files.iter().map(|file| (file.name.clone(), file.bytes, file.sha256.clone())).collect::<Vec<_>>();
        let expected = |files: &[(&str, u64, &str)]| files.iter().map(|(name, bytes, sum)| (name.to_string(), *bytes, sum.to_string())).collect::<Vec<_>>();
        assert_eq!(listed(&files.model), expected(&[
            ("config.json", 2_263, "b0253ea6c0d3bea6b1e19e91a02acfd3b53f4467362efcb5a3e6b16c9b3a9b7e"),
            ("preprocessor_config.json", 340, "7ccc62c6f2765af1f3b46c00c9b5894426835a05021c8b9c01eecb6dfb542711"),
            ("tokenizer.json", 2_710_337, "297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd"),
            ("vocabulary.json", 1_068_114, "c69260f2ab26d659b7c398f9a2b2b48ed0df16c3b47d7326782fd9cba71690c1"),
            ("model.bin", 1_617_884_929, "e76620f83d5f5b69efd3d87e3dc180c1bd21df9fbebacfd4335e5e1efcc018da")]));
        assert_eq!(listed(&files.archive), expected(&[("nvidia_cublas_cu12-12.9.2.10-py3-none-win_amd64.whl", 553_162_896, "623f43027d40d44ceadf0043f002bd25cf353e8f13ce90b9a87057019f560661")]));
        assert_eq!(files.model.sources, ["https://huggingface.co/dropbox-dash/faster-whisper-large-v3-turbo/resolve/0a363e9161cbc7ed1431c9597a8ceaf0c4f78fcf"]);
        assert_eq!(files.archive.sources, ["https://files.pythonhosted.org/packages/20/e2/fc9a0e985249d873150276d5afb02e39a66817fedbf1a385724393e505ed"]);
        assert_eq!((files.total(), files.unpacked() + files.model.total()), (2_174_828_879, 2_392_857_791));
        // The worker knows the model by this name, and the unpacking puts the libraries there.
        assert_eq!(files.model.ready(&files.models()), Path::new("whisper").join("models").join("large-v3-turbo"));
        assert_eq!(files.libraries.map(|(name, _)| name), ["nvidia/cublas/bin/cublas64_12.dll", "nvidia/cublas/bin/cublasLt64_12.dll"]);
    }
    #[test]
    fn one_number_covers_what_is_here_of_both_parts() {
        let folder = Folder::new();
        let files = tiny(&folder);
        assert_eq!((files.saved(), files.total()), (0, 150));
        folder.put("nvidia-12.9.2.10.wheel.part/package.whl", &[7; 60]);
        assert_eq!(files.saved(), 60);
        folder.put("nvidia-12.9.2.10.wheel/package.whl", &PACKAGE.1);
        assert_eq!(files.saved(), 100, "checked, but not unpacked yet");
        lay_libraries(&files, &files.libraries_folder());
        assert_eq!(files.saved(), 100);
        fs::remove_dir_all(folder.0.join("nvidia-12.9.2.10.wheel")).unwrap();
        fs::remove_dir_all(folder.0.join("nvidia-12.9.2.10.wheel.part")).unwrap();
        assert_eq!(files.saved(), 100, "the package has gone after the unpacking");
        folder.put("models/large-v3-turbo.part/config.json", &CONFIG.1);
        folder.put("models/large-v3-turbo.part/model.bin", &[9; 20]);
        assert_eq!(files.saved(), 125);
        folder.put("models/large-v3-turbo.part/model.bin", &[9; 46]);
        assert_eq!(files.saved(), 105, "a file longer than it should be is written anew");
        folder.put("models/large-v3-turbo/config.json", &CONFIG.1);
        folder.put("models/large-v3-turbo/model.bin", &WEIGHTS.1);
        assert_eq!(files.saved(), 150);
    }
    #[test]
    fn a_part_is_ready_when_every_file_has_its_size() {
        let folder = Folder::new();
        let files = tiny(&folder);
        assert!(!files.libraries_ready() && !files.model_ready());
        lay(&folder);
        assert!(files.libraries_ready() && files.model_ready());
        folder.put("nvidia-12.9.2.10/nvidia/cublas/bin/cublasLt64_12.dll", &[1; 29]);
        assert!(!files.libraries_ready() && files.model_ready());
        fs::remove_file(folder.0.join("models/large-v3-turbo/config.json")).unwrap();
        assert!(!files.model_ready());
    }
    #[test]
    fn a_removal_takes_all_of_turbo_and_nothing_else() {
        let folder = Folder::new();
        let files = tiny(&folder);
        lay(&folder);
        for rest in ["nvidia-12.9.2.10.part/License.txt", "nvidia-12.9.2.10.wheel/package.whl", "nvidia-12.9.2.10.wheel.part/package.whl", "models/large-v3-turbo.part/model.bin"] { folder.put(rest, b"x"); }
        for other in ["models/small/model.bin", "models/small.part/model.bin", "cache/x.pyc", "nvidia-13.0.0/x.dll"] { folder.put(other, b"x"); }
        files.remove_libraries().unwrap();
        assert_eq!(folder.names(""), ["cache", "models", "nvidia-13.0.0"]);
        assert_eq!(folder.names("models"), ["large-v3-turbo", "large-v3-turbo.part", "small", "small.part"]);
        files.remove_model().unwrap();
        assert_eq!(folder.names("models"), ["small", "small.part"]);
        // Nothing is left to remove.
        files.remove_libraries().and(files.remove_model()).unwrap();
    }
}
