# Melon~dae · Editor guide

Melon~dae prepares custom images and animations for Mudae. It is an independent application.

## Open and frame a card

- Press **Ctrl+O**, drop a file on the workspace, or use **Ctrl+V** to paste an image or files. The editor opens PNG, JPEG, WebP, BMP, TIFF, GIF, and APNG. TIFF opens the first page.
- For video, put FFmpeg and FFprobe in `bin/` next to the executable, or set `MELONDAE_FFMPEG_BIN` to the absolute path to that directory. The app supports MP4, WebM, MOV, MKV, and AVI with codecs available in that build.
- Choose Vertical (225×350), Landscape (350×225), Square (350×350), or Custom. Drag the crop box or one of its corners. The wheel zooms the crop around the cursor. **Pan**, **Fit**, and **100%** control the view.
- Cards start with a white inside border. Change its width or color with HEX, the eyedropper, or the color swatches. Choose **Result** to see the rendered card.

## Animation and export

- Use the timeline to navigate, play, and set in and out points. Open **Crop keyframes** to enable animated cropping, add keys, and adjust the frame.
- To remove or reorder frames, open **Frame order and selection**. For video, index the segment first. An edited list keeps its segment and sampling settings until you explicitly discard it.
- Press **Ctrl+E** to save. PNG preserves alpha and exact border color. JPEG offers quality and solid background controls. WebP encodes losslessly. To extract a still, switch from GIF to **Extract frame**.
- GIF options include original timing, alternate frame rates, profiles, order and speed changes, and transparency controls. The size target uses decimal MB. If no candidate fits, save the smallest verified attempt or adjust the settings and export again.
- If the destination exists, choose a different name. The editor preserves source files and existing destinations.

## Projects, queue, and library

- Press **Ctrl+S** to save the project and **Ctrl+Shift+S** to save a new copy. A `.melondae` project stores the edit and references its source media. If the source moves, select its new location when reopening the project. At startup the editor offers recovery when an automatic copy exists.
- To export a batch, open **Queue**, choose a destination folder, and add the current edit or files with shared settings. Select pending jobs and use **Preview** to see the first frame before applying a preset. Jobs run one at a time. An interrupted job can be retried. Enable automatic suffixes to avoid name collisions.
- **Presets** saves dimensions, GIF settings, or the edit and export settings. To update a preset, edit the card and select **Save current settings**. Import and export use individual JSON files.
- **Library** references existing exports. Add a character, series, or tags, search records, and locate moved files. A library record can create a copy in the application data directory. Export the current search as JSON or back up the entire SQLite database from Library.
- Use **Import URL…** for a direct public media link up to 100 MiB. In your browser, open the source page and select **Copy image address** on the image. The editor keeps a local copy so the project can reopen offline.

## Share with Mudae

- Open **Mudae**, enter an existing character, paste a direct HTTPS image link, and copy `$ai`. Run the command manually with moderator permissions.
- For Image Chest, export the card and choose **Share…**. Enter your token and choose whether to save it in Windows Credential Manager. **Test connection** checks the token without uploading. Select post visibility before choosing **Upload to Image Chest**.
- If you receive a post link, copy it as such or paste a direct image link to create the command. An authentication error points to the token or its permissions. If an HTTP code appears, the server replied and you can check the service status. The integration remains in beta pending a real GIF check on Image Chest and Mudae.

### Manage character galleries

- Open **My galleries** in the editor toolbar and choose **Load my posts**. Find a gallery by title or local tag and load more pages as needed.
- In **Images**, switch between **Thumbnails** and **List**. Adjust thumbnail size, search by name or format, and sort by name, format, or post order. Ctrl-click toggles an image and Shift-click selects a range in the current view. Double-click to preview an image. With one image selected, the toolbar offers **Preview**, **Edit image**, **Copy link**, and **Delete from Image Chest…**.
- In **Post**, edit the title, visibility, NSFW status, or local tags. Choose **Save to Image Chest** for remote changes. **Delete from Image Chest…** asks for confirmation before removing the remote file. Check whether its link is already in use in Mudae before deleting it.
- To create a gallery, choose **New gallery**, enter a title, select your files, and choose **Create post and upload images**. A 40-file selection creates one post with 20 files and appends the next 20 to it. Check the confirmed count if an upload stops. After an uncertain response, review the Image Chest gallery and select only the missing files again.
- The `$ai` name and local tags can be saved for each gallery. To edit Image Chest tags, follow the post link. Its public API documents title, visibility, and NSFW status as editable fields.
- In **Mudae**, confirm the exact character name and choose **Generate $ai commands**. The commands use supported links from the selection, or from the entire gallery when no images are selected. Each command is capped at 2,000 characters and the maximum number of links is adjustable. Copy and paste each command separately. Mudae applies the server's permissions and its per-character limits.

## Installation and troubleshooting

- Extract the portable ZIP in full to a writable folder. Keep `portable.flag` and `bin` next to `melondae.exe`. The per-user installer can create a Start menu shortcut. Uninstalling preserves the editor data and exports.
- If the editor reports that FFmpeg is missing, check that both helper programs and their DLLs are in `bin`. If an individual file fails, check its codec or re-export it as H.264 MP4 from its source application.
- If the destination is protected, busy, or full, export to a writable folder and check the free space. The editor preserves the original and existing exports. Diagnostic logs are stored alongside the editor data.

## Data and build

The application saves language, theme, and other preferences in `%LOCALAPPDATA%\Melondae\settings.json`. A `portable.flag` file next to the executable switches this to `data/settings.json` beside the executable.

To build on Windows x64, use Rustup and a developer shell with MSVC and the Windows SDK. Run `cargo run -p melondae-app --locked`. On a 4 GB machine, use `CARGO_BUILD_JOBS=1`.
