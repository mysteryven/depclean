use std::{path::PathBuf, sync::Arc};

use napi::{bindgen_prelude::*, Env};
use napi_derive::napi;

mod scan;
mod vue;

use scan::{Detectors, Lang, ScanOptions};

/// Finds the modules used by JavaScript and TypeScript files.
#[napi]
pub struct Scanner {
    options: Arc<ScanOptions>,
    pool: rayon::ThreadPool,
}

#[napi]
impl Scanner {
    /// `deps` are the declared dependencies, `detectors` the names of the
    /// detectors to run. Unknown detector names are an error.
    #[napi(constructor)]
    pub fn new(deps: Vec<String>, detectors: Vec<String>) -> Result<Self> {
        let detectors = Detectors::from_names(&detectors)
            .map_err(|name| Error::from_reason(format!("Unknown detector: {name}")))?;
        // The parser is recursive, so give deeply nested code more room than
        // the 2 MiB default. Only the part that gets used takes up memory.
        let pool = rayon::ThreadPoolBuilder::new()
            .stack_size(256 * 1024 * 1024)
            .build()
            .map_err(|error| Error::from_reason(error.to_string()))?;
        Ok(Self {
            options: Arc::new(ScanOptions::new(deps, detectors)),
            pool,
        })
    }

    /// Resolves to the raw specifiers used by the file, in source order.
    /// Resolves to `null` when the file has to go through Babel instead.
    #[napi(ts_return_type = "Promise<string[] | null>")]
    pub fn scan<'env>(
        &self,
        env: &'env Env,
        filename: String,
        lang: String,
    ) -> Result<Object<'env>> {
        let lang = match lang.as_str() {
            "jsx" => Lang::Jsx,
            "typescript" => Lang::TypeScript,
            "vue" => Lang::Vue,
            _ => return Err(Error::from_reason(format!("Unknown language: {lang}"))),
        };
        let (deferred, promise) = env.create_deferred()?;
        let options = Arc::clone(&self.options);
        self.pool.spawn(move || {
            let found = scan::scan_file(&PathBuf::from(filename), lang, &options);
            deferred.resolve(move |_| Ok(found));
        });
        Ok(promise)
    }
}
