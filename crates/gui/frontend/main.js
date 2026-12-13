    const invoke = (window.__TAURI__ && window.__TAURI__.core)
      ? window.__TAURI__.core.invoke
      : (cmd, args) => Promise.resolve(null);

    let currentConfig = defaultConfig();

    function defaultAttrs() {
      return { readonly: false, hidden: false, system: false, archive: false,
               compressed: false, not_indexed: false, encrypted: false,
               temporary: false, offline: false };
    }

    function defaultConfig() {
      return {
        schema_version: 1,
        sources: [''], destination: '',
        copy_mode: { purge: false, move_files: false, consolidate: false,
                     verify_after_copy: false, dirs_only: false, preprocess: false },
        compare: { size: 'AlwaysCopy', timestamp: null,
                   timestamp_fields: { creation: false, last_access: false, last_write: true },
                   attribute_different: false, security_same: false, security_different: false,
                   not_exists: false, exists: false, force_overwrite_readonly: false },
        filter: { include_files: [], include_dirs: [], exclude_files: [], exclude_dirs: [],
                  include_file_attrs: defaultAttrs(), include_dir_attrs: defaultAttrs(),
                  exclude_file_attrs: defaultAttrs(), exclude_dir_attrs: defaultAttrs(),
                  include_after: null, include_before: null, exclude_after: null, exclude_before: null },
        metadata: { copy_timestamps: false, copy_attributes: false, copy_security: false,
                    security_fields: { dacl: false, group: false, owner: false, sacl: false },
                    set_date: null,
                    attribute_mutation: { set: defaultAttrs(), clear: defaultAttrs() } },
        concurrency: { directory_copy_threads: 4, per_file_copy_threads: 1,
                       file_copy_block_size: 262144, search_threads: 4, search_cache_depth: 256,
                       no_system_cache: false, serialize_disk_access: false, process_priority: 'Normal' },
        error: { retry_count: 3, retry_interval_secs: 5, suppress_error_dialogs: false },
        scheduling: { start_after: null, wait_for_source: false,
                      pre_copy_command: null, post_copy_command: null },
        logging: { mode: 'Append', log_file: null,
                   fields: { source_path: false, dest_path: false, copied_files: false,
                              purged_file_list: false, purged_count: false, purged_size: false,
                              copied_count: false, copied_size: false, source_file_count: false,
                              source_size: false, source_dir_count: false, avg_performance: false,
                              elapsed_time: false, error_file: false } },
        network: { ftp_account: null },
        verify: 'None', collision: 'Skip', dry_run: false,
      };
    }

    // ── Toolbar ─────────────────────────────────────────────────────────
    function updateSrcBadge() {
      var extra = (currentConfig.sources || []).filter(Boolean).length - 1;
      var badge = document.getElementById('src-extra-badge');
      if (extra > 0) {
        badge.textContent = '+' + extra + ' more source' + (extra === 1 ? '' : 's');
        badge.style.display = '';
      } else {
        badge.style.display = 'none';
      }
    }

    window.syncToolbarToConfig = function () {
      currentConfig.sources[0] = document.getElementById('src-input').value;
      currentConfig.destination = document.getElementById('dst-input').value;
    };

    window.browseToolbar = async function (which) {
      const path = await invoke('pick_folder');
      if (!path) return;
      if (which === 'src') {
        document.getElementById('src-input').value = path;
        currentConfig.sources[0] = path;
        updateSrcBadge();
      } else {
        document.getElementById('dst-input').value = path;
        currentConfig.destination = path;
      }
    };

    // ── Modal source rows ────────────────────────────────────────────────
    window.addSourceRow = function (value) {
      const list = document.getElementById('sources-list');
      const row = document.createElement('div');
      row.className = 'source-row';
      const inp = document.createElement('input');
      inp.type = 'text'; inp.placeholder = 'Source path\u2026'; inp.value = value || '';
      const browse = document.createElement('button');
      browse.className = 'btn-sm'; browse.textContent = '\u2026';
      browse.onclick = async () => { const p = await invoke('pick_folder'); if (p) inp.value = p; };
      const remove = document.createElement('button');
      remove.className = 'btn-sm remove'; remove.textContent = '\u2715';
      remove.onclick = () => { if (list.children.length > 1) row.remove(); };
      row.appendChild(inp); row.appendChild(browse); row.appendChild(remove);
      list.appendChild(row);
    };

    window.browseModal = async function (id) {
      const path = await invoke('pick_folder');
      if (path) document.getElementById(id).value = path;
    };

    function getModalSources() {
      return Array.from(document.querySelectorAll('#sources-list .source-row input'))
        .map(function (i) { return i.value.trim(); }).filter(Boolean);
    }

    // ── Tabs ─────────────────────────────────────────────────────────────
    window.showTab = function (name) {
      document.querySelectorAll('#modal-tab-bar .tab').forEach(function (b) { b.classList.remove('active'); });
      document.querySelectorAll('.tab-panel').forEach(function (p) { p.classList.remove('active'); });
      var tab = document.getElementById('tab-' + name);
      if (tab) tab.classList.add('active');
      var btn = document.querySelector('#modal-tab-bar button[data-arg="' + name + '"]');
      if (btn) btn.classList.add('active');
    };

    window.toggleTsOptions = function () {
      document.getElementById('ts-options').style.display =
        document.getElementById('pm-ts-enable').checked ? '' : 'none';
    };

    // ── Config <-> Modal ─────────────────────────────────────────────────
    function configToModal(cfg) {
      var srcs = (cfg.sources && cfg.sources.length) ? cfg.sources : [''];
      document.getElementById('sources-list').innerHTML = '';
      srcs.forEach(function (s) { addSourceRow(s); });
      document.getElementById('pm-dst').value = cfg.destination || '';
      document.getElementById('pm-purge').checked       = cfg.copy_mode.purge;
      document.getElementById('pm-move').checked        = cfg.copy_mode.move_files;
      document.getElementById('pm-consolidate').checked = cfg.copy_mode.consolidate;
      document.getElementById('pm-verify').checked      = cfg.copy_mode.verify_after_copy;
      document.getElementById('pm-preprocess').checked  = cfg.copy_mode.preprocess;
      document.getElementById('pm-dirsonly').checked    = cfg.copy_mode.dirs_only;
      document.getElementById('pm-dryrun').checked      = cfg.dry_run || false;
      document.querySelectorAll('input[name=pm-size]').forEach(function (r) { r.checked = (r.value === cfg.compare.size); });
      var tsOn = cfg.compare.timestamp !== null;
      document.getElementById('pm-ts-enable').checked = tsOn;
      document.getElementById('ts-options').style.display = tsOn ? '' : 'none';
      if (tsOn) {
        document.querySelectorAll('input[name=pm-ts-mode]').forEach(function (r) { r.checked = (r.value === cfg.compare.timestamp); });
      }
      document.getElementById('pm-ts-creation').checked   = cfg.compare.timestamp_fields.creation;
      document.getElementById('pm-ts-lastwrite').checked  = cfg.compare.timestamp_fields.last_write;
      document.getElementById('pm-ts-lastaccess').checked = cfg.compare.timestamp_fields.last_access;
      document.getElementById('pm-force-rw').checked   = cfg.compare.force_overwrite_readonly;
      document.getElementById('pm-not-exists').checked = cfg.compare.not_exists;
      document.getElementById('pm-exists').checked     = cfg.compare.exists;
      var c = cfg.concurrency;
      document.getElementById('pm-dir-threads').value             = c.directory_copy_threads;
      document.getElementById('pm-dir-threads-val').textContent   = c.directory_copy_threads;
      document.getElementById('pm-search-cache').value            = c.search_cache_depth;
      document.getElementById('pm-search-cache-val').textContent  = c.search_cache_depth;
      document.getElementById('pm-block-size').value     = String(c.file_copy_block_size);
      document.getElementById('pm-no-cache').checked     = c.no_system_cache;
      document.getElementById('pm-priority').value       = c.process_priority;
      // Metadata
      var mt = cfg.metadata || {};
      document.getElementById('pm-copy-ts').checked    = !!mt.copy_timestamps;
      document.getElementById('pm-copy-attrs').checked = !!mt.copy_attributes;
      document.getElementById('pm-copy-sec').checked   = !!mt.copy_security;
      // Collision
      document.getElementById('pm-collision').value = cfg.collision || 'Skip';
      document.getElementById('pm-inc-files').value = (cfg.filter.include_files || []).join('\n');
      document.getElementById('pm-exc-files').value = (cfg.filter.exclude_files || []).join('\n');
      document.getElementById('pm-inc-dirs').value  = (cfg.filter.include_dirs  || []).join('\n');
      document.getElementById('pm-exc-dirs').value  = (cfg.filter.exclude_dirs  || []).join('\n');
      document.getElementById('pm-retry').value                   = cfg.error.retry_count;
      document.getElementById('pm-retry-val').textContent          = cfg.error.retry_count;
      document.getElementById('pm-retry-interval').value           = cfg.error.retry_interval_secs;
      document.getElementById('pm-retry-interval-val').textContent = cfg.error.retry_interval_secs;
      document.getElementById('pm-suppress-errors').checked = cfg.error.suppress_error_dialogs;
      var pre = cfg.scheduling.pre_copy_command;
      document.getElementById('pm-pre-exe').value  = pre ? pre.executable : '';
      document.getElementById('pm-pre-args').value = pre ? pre.args.join(' ') : '';
      var post = cfg.scheduling.post_copy_command;
      document.getElementById('pm-post-exe').value  = post ? post.executable : '';
      document.getElementById('pm-post-args').value = post ? post.args.join(' ') : '';
      var startAt = cfg.scheduling.start_after;
      document.getElementById('pm-start-at').value = startAt
        ? new Date(startAt * 1000).toISOString().slice(0, 16) : '';
      document.getElementById('pm-fatal-errors').value = (cfg.error.fatal_error_codes || []).join(', ');
    }

    function modalToConfig() {
      var cfg = JSON.parse(JSON.stringify(currentConfig));
      cfg.sources     = getModalSources();
      cfg.destination = document.getElementById('pm-dst').value.trim();
      cfg.copy_mode.purge             = document.getElementById('pm-purge').checked;
      cfg.copy_mode.move_files        = document.getElementById('pm-move').checked;
      cfg.copy_mode.consolidate       = document.getElementById('pm-consolidate').checked;
      cfg.copy_mode.verify_after_copy = document.getElementById('pm-verify').checked;
      cfg.copy_mode.preprocess        = document.getElementById('pm-preprocess').checked;
      cfg.copy_mode.dirs_only         = document.getElementById('pm-dirsonly').checked;
      cfg.dry_run                     = document.getElementById('pm-dryrun').checked;
      var sizeEl = document.querySelector('input[name=pm-size]:checked');
      cfg.compare.size = sizeEl ? sizeEl.value : 'AlwaysCopy';
      var tsOn = document.getElementById('pm-ts-enable').checked;
      if (tsOn) {
        var m = document.querySelector('input[name=pm-ts-mode]:checked');
        cfg.compare.timestamp = m ? m.value : 'SkipIfSame';
      } else {
        cfg.compare.timestamp = null;
      }
      cfg.compare.timestamp_fields = {
        creation:    document.getElementById('pm-ts-creation').checked,
        last_write:  document.getElementById('pm-ts-lastwrite').checked,
        last_access: document.getElementById('pm-ts-lastaccess').checked,
      };
      cfg.compare.force_overwrite_readonly = document.getElementById('pm-force-rw').checked;
      cfg.compare.not_exists = document.getElementById('pm-not-exists').checked;
      cfg.compare.exists     = document.getElementById('pm-exists').checked;
      cfg.concurrency.directory_copy_threads = parseInt(document.getElementById('pm-dir-threads').value)    || 4;
      cfg.concurrency.search_cache_depth     = parseInt(document.getElementById('pm-search-cache').value)   || 256;
      cfg.concurrency.file_copy_block_size   = parseInt(document.getElementById('pm-block-size').value)     || 262144;
      cfg.concurrency.no_system_cache        = document.getElementById('pm-no-cache').checked;
      cfg.concurrency.process_priority       = document.getElementById('pm-priority').value;
      cfg.metadata = cfg.metadata || {};
      cfg.metadata.copy_timestamps  = document.getElementById('pm-copy-ts').checked;
      cfg.metadata.copy_attributes  = document.getElementById('pm-copy-attrs').checked;
      cfg.metadata.copy_security    = document.getElementById('pm-copy-sec').checked;
      cfg.collision = document.getElementById('pm-collision').value;
      function lines(id) { return document.getElementById(id).value.split('\n').map(function (s) { return s.trim(); }).filter(Boolean); }
      cfg.filter.include_files = lines('pm-inc-files');
      cfg.filter.exclude_files = lines('pm-exc-files');
      cfg.filter.include_dirs  = lines('pm-inc-dirs');
      cfg.filter.exclude_dirs  = lines('pm-exc-dirs');
      cfg.error.retry_count           = parseInt(document.getElementById('pm-retry').value)          || 0;
      cfg.error.retry_interval_secs   = parseInt(document.getElementById('pm-retry-interval').value) || 0;
      cfg.error.suppress_error_dialogs = document.getElementById('pm-suppress-errors').checked;
      var preExe  = document.getElementById('pm-pre-exe').value.trim();
      var preArgs = document.getElementById('pm-pre-args').value.trim();
      cfg.scheduling.pre_copy_command  = preExe  ? { executable: preExe,  args: preArgs  ? preArgs.split(/\s+/)  : [] } : null;
      var postExe  = document.getElementById('pm-post-exe').value.trim();
      var postArgs = document.getElementById('pm-post-args').value.trim();
      cfg.scheduling.post_copy_command = postExe ? { executable: postExe, args: postArgs ? postArgs.split(/\s+/) : [] } : null;
      var startAtVal = document.getElementById('pm-start-at').value;
      cfg.scheduling.start_after = startAtVal
        ? Math.floor(new Date(startAtVal).getTime() / 1000) : null;
      cfg.error.fatal_error_codes = document.getElementById('pm-fatal-errors').value
        .split(',').map(function (s) { return parseInt(s.trim()); }).filter(function (n) { return !isNaN(n); });
      return cfg;
    }

    // ── Modal open/close ─────────────────────────────────────────────────
    window.openNewProfileModal = function () {
      document.getElementById('modal-title').textContent = 'New Profile';
      document.getElementById('pm-name').value = '';
      configToModal(defaultConfig());
      showTab('paths');
      document.getElementById('profile-modal').classList.add('open');
      document.getElementById('pm-name').focus();
    };

    window.openEditProfileModal = function () {
      document.getElementById('modal-title').textContent = 'Edit Profile';
      document.getElementById('pm-name').value = document.getElementById('profile-select').value || '';
      configToModal(currentConfig);
      showTab('paths');
      document.getElementById('profile-modal').classList.add('open');
    };

    window.closeProfileModal = function () {
      document.getElementById('profile-modal').classList.remove('open');
    };

    window.saveProfileFromModal = async function () {
      var name = document.getElementById('pm-name').value.trim();
      if (!name) { document.getElementById('pm-name').focus(); alert('Enter a profile name.'); return; }
      var cfg = modalToConfig();
      currentConfig = cfg;
      document.getElementById('src-input').value = cfg.sources[0] || '';
      document.getElementById('dst-input').value = cfg.destination || '';
      updateSrcBadge();
      try {
        await invoke('save_profile', { name: name, configJson: JSON.stringify(cfg) });
        setStatus('Profile "' + name + '" saved.');
        closeProfileModal();
        await loadProfiles();
        document.getElementById('profile-select').value = name;
      } catch (e) { showError(String(e)); }
    };

    // ── Profile dropdown ─────────────────────────────────────────────────
    async function loadProfiles() {
      try {
        var names = await invoke('list_profiles');
        var sel = document.getElementById('profile-select');
        var prev = sel.value;
        sel.innerHTML = '<option value="">\u2014 select \u2014</option>';
        if (names) names.forEach(function (n) {
          var o = document.createElement('option'); o.value = n; o.textContent = n; sel.appendChild(o);
        });
        if (prev && names && names.includes(prev)) sel.value = prev;
      } catch (e) { showError(String(e)); }
    }

    window.onProfileSelect = async function () {
      var name = document.getElementById('profile-select').value;
      if (!name) return;
      try {
        var json = await invoke('load_profile', { name: name });
        currentConfig = JSON.parse(json);
        document.getElementById('src-input').value = (currentConfig.sources && currentConfig.sources[0]) || '';
        document.getElementById('dst-input').value = currentConfig.destination || '';
        updateSrcBadge();
        setStatus('Profile "' + name + '" loaded.');
      } catch (e) { showError(String(e)); }
    };

    window.deleteSelectedProfile = async function () {
      var name = document.getElementById('profile-select').value;
      if (!name) { alert('Select a profile first.'); return; }
      if (!confirm('Delete profile "' + name + '"?')) return;
      try {
        await invoke('delete_profile', { name: name });
        await loadProfiles();
        setStatus('Profile "' + name + '" deleted.');
      } catch (e) { showError(String(e)); }
    };

    // ── Job execution ────────────────────────────────────────────────────
    let pollTimer = null;
    let activePollTimer = null;
    let lastSeq = 0;
    let queueFilter = 'all';
    let jobStartTime = null;
    let failCount = 0;
    const workerSpeed = {};

    // ── Virtual scroller state ──────────────────────────────────────────
    const VS_ROW_H = 32;   // px — must match .queue-item height
    const VS_OVER  = 12;   // extra rows rendered above/below visible window
    const VS_CAP   = 10000; // maximum stored rows
    let vsAllRows  = [];   // all CompletedItem data, newest first
    let vsFilter   = 'all';

    function vsFilteredRows() {
      if (vsFilter === 'all') return vsAllRows;
      return vsAllRows.filter(function (r) { return r.outcome === vsFilter; });
    }

    function vsRender() {
      var sp = document.getElementById('vs-spacer');
      var vp = document.getElementById('vs-viewport');
      if (!sp || !vp) return;
      var rows   = vsFilteredRows();
      var totalH = rows.length * VS_ROW_H;
      sp.style.height = totalH + 'px';
      if (rows.length === 0) { vp.innerHTML = ''; return; }
      var ql       = document.getElementById('queue-list');
      var cs       = document.getElementById('completed-section');
      var relScroll = Math.max(0, ql.scrollTop - cs.offsetTop);
      var visH      = ql.clientHeight;
      var first = Math.max(0, Math.floor(relScroll / VS_ROW_H) - VS_OVER);
      var last  = Math.min(rows.length, Math.ceil((relScroll + visH) / VS_ROW_H) + VS_OVER);
      vp.style.top = (first * VS_ROW_H) + 'px';
      var html = '';
      for (var i = first; i < last; i++) {
        var item = rows[i];
        var icon, cls;
        if (item.outcome === 'copied')       { icon = '&#x2714;'; cls = 'done-row'; }
        else if (item.outcome === 'failed')  { icon = '&#x2718;'; cls = 'failed-row'; }
        else                                 { icon = '&mdash;';   cls = 'skipped-row'; }
        html += '<div class="queue-item comp-row ' + cls + '" data-outcome="' + item.outcome + '">'
          + '<span class="icon">' + icon + '</span>'
          + '<span class="path">' + escHtml(item.name) + '</span>'
          + '<span class="size">' + fmtBytes(item.total_bytes) + '</span>'
          + '<div class="row-bar-wrap"></div><span class="row-speed"></span>'
          + (item.outcome === 'failed' && item.src_path
              ? '<button class="retry-btn" title="Retry" data-click="retryRow" data-arg="' + item.seq + '">&#x21ba;</button>'
              : '')
          + '</div>';
      }
      vp.innerHTML = html;
    }

    window.retryRow = function (seq) {
      var row = vsAllRows.find(function (r) { return r.seq === Number(seq); });
      if (row) retryItem(row.seq, row.src_path);
    };

    window.retryItem = async function (seq, srcPath) {
      try {
        await invoke('retry_item', { seq });
        setStatus('Retry succeeded: ' + srcPath.split(/[\\/]/).pop());
      } catch (e) {
        setStatus('Retry failed: ' + e);
      }
    };

    function trackSpeed(workerId, bytesWritten) {
      var now = performance.now();
      if (!workerSpeed[workerId]) {
        workerSpeed[workerId] = { prevBytes: bytesWritten, prevTs: now, ema: 0 };
        return 0;
      }
      var s = workerSpeed[workerId];
      var dt = (now - s.prevTs) / 1000;
      if (dt < 0.01) return s.ema;
      var bps = Math.max(0, bytesWritten - s.prevBytes) / dt;
      var alpha = 1 - Math.exp(-dt / 2);
      s.ema = alpha * bps + (1 - alpha) * s.ema;
      s.prevBytes = bytesWritten; s.prevTs = now;
      return s.ema;
    }

    window.setQueueFilter = function (f) {
      queueFilter = f;
      // Map queue filter to virtual-scroller outcome filter.
      vsFilter = (f === 'all' || f === 'active') ? 'all' : f;
      var ql = document.getElementById('queue-list');
      ql.className = 'filter-' + f;
      document.querySelectorAll('.qf-btn').forEach(function (b) {
        b.classList.toggle('active', b.dataset.filter === f);
      });
      vsRender();
    };

    function escHtml(s) {
      return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    }

    async function updateActiveRows() {
      var items = await invoke('get_queue_items').catch(function () { return []; });
      var sec = document.getElementById('active-section');
      if (!items || items.length === 0) { sec.innerHTML = ''; return; }
      var html = '';
      items.forEach(function (item) {
        var bps  = trackSpeed(item.worker_id, item.bytes_written);
        var pct  = item.total_bytes > 0 ? Math.min(100, item.bytes_written / item.total_bytes * 100) : 0;
        var name = item.src.replace(/.*[\\\/]/, '');
        var speedStr = bps > 1 ? fmtBytes(bps) + '/s' : '\u2026';
        html += '<div class="queue-item active-row">'
          + '<span class="icon">&#x25B6;</span>'
          + '<span class="path" title="' + escHtml(item.src) + '">' + escHtml(name) + '</span>'
          + '<span class="size">' + fmtBytes(item.total_bytes) + '</span>'
          + '<div class="row-bar-wrap"><div class="row-bar-track">'
          + '<div class="row-bar-fill" style="width:' + pct.toFixed(1) + '%"></div></div></div>'
          + '<span class="row-speed">' + speedStr + '</span>'
          + '</div>';
      });
      sec.innerHTML = html;
    }

    function addCompletedRows(items) {
      if (!items || items.length === 0) return;
      // Prepend new items (newest first) into the virtual-scroller data array.
      var newFailed = 0;
      for (var i = items.length - 1; i >= 0; i--) {
        vsAllRows.unshift(items[i]);
        if (items[i].outcome === 'failed') { failCount++; newFailed++; }
      }
      // Hard-cap to VS_CAP rows to bound memory.
      if (vsAllRows.length > VS_CAP) vsAllRows.length = VS_CAP;
      if (newFailed > 0) {
        var badge = document.getElementById('fail-badge');
        badge.textContent = failCount; badge.style.display = '';
      }
      vsRender();
    }

    window.startJob = async function () {
      var src = document.getElementById('src-input').value.trim();
      var dst = document.getElementById('dst-input').value.trim();
      if (!src || !dst) { alert('Set source and destination first.'); return; }
      var cfg = JSON.parse(JSON.stringify(currentConfig));
      // Sync toolbar value into sources[0]; preserve additional sources from modal.
      if (!cfg.sources || cfg.sources.length === 0) cfg.sources = [src];
      else cfg.sources[0] = src;
      cfg.destination = dst;
      resetUI(); setStatus('Starting\u2026');
      jobStartTime = Date.now();
      document.getElementById('btn-start').disabled  = true;
      document.getElementById('btn-cancel').disabled = false;
      document.getElementById('btn-pause').disabled  = false;
      try {
        // Commands run with the user's rights, so show them first.
        var sc = cfg.scheduling || {};
        var hooks = [sc.pre_copy_command, sc.post_copy_command]
          .filter(function (h) { return h && h.executable; })
          .map(function (h) { return [h.executable].concat(h.args || []).join(' '); });
        var allow = hooks.length > 0 && !cfg.dry_run
          && window.confirm('This job runs these commands:\n\n' + hooks.join('\n') + '\n\nRun them?');
        var warnings = await invoke('start_job', { request: { config_json: JSON.stringify(cfg), allow_hooks: allow } });
        if (warnings && warnings.length) showError(warnings.join('; '));
        pollTimer      = setInterval(poll, 300);
        activePollTimer = setInterval(updateActiveRows, 50);
      } catch (e) { showError(String(e)); resetButtons(); }
    };

    async function poll() {
      try {
        var p = await invoke('get_progress');
        if (p) updateStats(p);
        var completions = await invoke('get_recent_completions', { sinceSeq: lastSeq })
          .catch(function () { return []; });
        if (completions && completions.length > 0) {
          lastSeq = completions[completions.length - 1].seq;
          addCompletedRows(completions);
        }
        if (p) {
          var isPaused = !!p.paused;
          document.getElementById('btn-pause').style.display  = isPaused ? 'none' : '';
          document.getElementById('btn-resume').style.display = isPaused ? '' : 'none';
          // Update system-tray tooltip.
          var total  = p.files_planned > 0 ? p.files_planned : (p.files_found || 0);
          var done   = (p.files_copied || 0) + (p.files_skipped || 0) + (p.files_failed || 0);
          var pct    = total > 0 ? Math.min(100, Math.round(done / total * 100)) : 0;
          var tip    = p.finished ? 'VidesCopy \u2014 Idle'
                     : isPaused   ? 'VidesCopy \u2014 Paused'
                     : 'VidesCopy \u2014 ' + pct + '% (' + fmtBytes(p.bytes_copied || 0) + ')';
          invoke('update_tray_tooltip', { label: tip }).catch(function () {});
        }
        if (p && p.finished) {
          clearInterval(pollTimer); clearInterval(activePollTimer);
          document.getElementById('active-section').innerHTML = '';
          resetButtons();
          showSummaryShelf(p);
          setStatus(p.error ? 'Error: ' + p.error : 'Job complete.');
          if (p.error) showError(p.error);
          sendJobNotification(p);
        }
      } catch (e) {
        clearInterval(pollTimer); clearInterval(activePollTimer);
        showError(String(e)); resetButtons();
      }
    }

    function sendJobNotification(p) {
      if (!('Notification' in window)) return;
      var elapsed = jobStartTime ? Math.round((Date.now() - jobStartTime) / 1000) + 's' : '';
      var title = p.error ? 'VidesCopy \u2014 Job Failed' : 'VidesCopy \u2014 Job Complete';
      var body  = (p.files_copied  || 0).toLocaleString() + ' copied, '
                + (p.files_skipped || 0).toLocaleString() + ' skipped, '
                + (p.files_failed  || 0).toLocaleString() + ' failed'
                + (elapsed ? ' \u2014 ' + elapsed : '');
      function notify() { new Notification(title, { body: body, silent: true }); }
      if (Notification.permission === 'granted') {
        notify();
      } else if (Notification.permission !== 'denied') {
        Notification.requestPermission().then(function (perm) {
          if (perm === 'granted') notify();
        });
      }
    }

    window.cancelJob = async function () {
      await invoke('cancel_job');
      clearInterval(pollTimer); clearInterval(activePollTimer);
      document.getElementById('active-section').innerHTML = '';
      resetButtons(); setStatus('Cancelled.');
    };

    window.pauseJob = async function () {
      await invoke('pause_job');
      document.getElementById('btn-pause').style.display  = 'none';
      document.getElementById('btn-resume').style.display = '';
    };

    window.resumeJob = async function () {
      await invoke('resume_job');
      document.getElementById('btn-pause').style.display  = '';
      document.getElementById('btn-resume').style.display = 'none';
    };

    function fmtDuration(secs) {
      if (secs < 60) return secs + 's';
      var m = Math.floor(secs / 60), s = secs % 60;
      if (m < 60) return m + 'm ' + s + 's';
      var h = Math.floor(m / 60); m = m % 60;
      return h + 'h ' + m + 'm';
    }

    function updateStats(p) {
      document.getElementById('s-found').textContent   = (p.files_found   || 0).toLocaleString();
      document.getElementById('s-copied').textContent  = (p.files_copied  || 0).toLocaleString();
      document.getElementById('s-skipped').textContent = (p.files_skipped || 0).toLocaleString();
      document.getElementById('s-failed').textContent  = (p.files_failed  || 0).toLocaleString();
      document.getElementById('s-bytes').textContent   = fmtBytes(p.bytes_copied || 0);
      var fill   = document.getElementById('prog-fill');
      var total  = p.files_planned > 0 ? p.files_planned : (p.files_found || 0);
      var done   = (p.files_copied || 0) + (p.files_skipped || 0) + (p.files_failed || 0);
      if (total === 0 && done === 0) {
        fill.classList.add('indeterminate');
        document.getElementById('s-eta').textContent = '';
      } else {
        fill.classList.remove('indeterminate');
        fill.style.width = (total > 0 ? Math.min(100, done / total * 100) : 0).toFixed(1) + '%';
        // ETA
        var etaEl = document.getElementById('s-eta');
        if (jobStartTime && total > 0 && done > 0 && done < total) {
          var elapsedS = (Date.now() - jobStartTime) / 1000;
          var etaSecs  = Math.round(elapsedS * (total - done) / done);
          etaEl.textContent = 'ETA ' + fmtDuration(etaSecs);
        } else {
          etaEl.textContent = '';
        }
      }
    }

    function showSummaryShelf(p) {
      var elapsed = jobStartTime ? ((Date.now() - jobStartTime) / 1000).toFixed(1) + 's' : '';
      var skippedCount = p.files_skipped || 0;
      var failedCount  = p.files_failed  || 0;
      document.getElementById('sum-copied').textContent  = (p.files_copied  || 0).toLocaleString() + ' copied';
      document.getElementById('sum-skipped').textContent = skippedCount.toLocaleString() + ' skipped';
      document.getElementById('sum-failed').textContent  = failedCount.toLocaleString() + ' failed';
      document.getElementById('sum-skipped').style.cursor = skippedCount > 0 ? 'pointer' : '';
      document.getElementById('sum-failed').style.cursor  = failedCount  > 0 ? 'pointer' : '';
      document.getElementById('sum-bytes').textContent   = fmtBytes(p.bytes_copied || 0);
      document.getElementById('sum-time').textContent    = elapsed;
      document.getElementById('summary-shelf').style.display = '';
    }

    function resetUI() {
      ['s-found', 's-copied', 's-skipped', 's-failed'].forEach(function (id) {
        document.getElementById(id).textContent = '0';
      });
      document.getElementById('s-bytes').textContent              = '0 B';
      document.getElementById('s-eta').textContent                = '';
      var fill = document.getElementById('prog-fill');
      fill.classList.remove('indeterminate');
      fill.style.width                                             = '0%';
      document.getElementById('active-section').innerHTML         = '';
      vsAllRows = []; vsFilter = 'all'; vsRender();
      document.getElementById('error-msg').style.display          = 'none';
      document.getElementById('summary-shelf').style.display      = 'none';
      var badge = document.getElementById('fail-badge');
      badge.textContent = '0'; badge.style.display = 'none';
      Object.keys(workerSpeed).forEach(function (k) { delete workerSpeed[k]; });
      invoke('update_tray_tooltip', { label: 'VidesCopy \u2014 Idle' }).catch(function () {});
      lastSeq = 0; failCount = 0; jobStartTime = null;
      setQueueFilter('all');
    }

    function resetButtons() {
      document.getElementById('btn-start').disabled  = false;
      document.getElementById('btn-cancel').disabled = true;
      document.getElementById('btn-pause').disabled  = true;
      document.getElementById('btn-resume').disabled = true;
      document.getElementById('btn-pause').style.display  = '';
      document.getElementById('btn-resume').style.display = 'none';
    }

    function setStatus(msg) { document.getElementById('status-bar').textContent = msg; }

    function showError(msg) {
      var el = document.getElementById('error-msg');
      el.textContent = '\u26A0 ' + msg; el.style.display = 'block';
    }

    function fmtBytes(n) {
      if (n < 1024)       return n + ' B';
      if (n < 1048576)    return (n / 1024).toFixed(1) + ' KB';
      if (n < 1073741824) return (n / 1048576).toFixed(1) + ' MB';
      return (n / 1073741824).toFixed(2) + ' GB';
    }

    window.generateCli = function () {
      var cfg = modalToConfig();
      var parts = ['videscopy copy'];
      // Double quotes; a trailing backslash must be doubled or it escapes the quote.
      function quote(v) {
        return '"' + String(v).replace(/"/g, '\\"').replace(/\\+$/, function (m) { return m + m; }) + '"';
      }
      function flag(on, name) { if (on) parts.push(name); }
      // `=` keeps values that start with a dash from being read as flags.
      function value(name, v) { parts.push(name + '=' + quote(v)); }
      function each(list, name) { (list || []).forEach(function (v) { value(name, v); }); }
      function num(name, v, fallback) {
        if (v !== undefined && v !== null && v !== fallback) parts.push(name + '=' + v);
      }
      function attrs(set, table) {
        table.forEach(function (row) { flag(set && set[row[0]], row[1]); });
      }

      (cfg.sources || []).forEach(function (s) { if (s) parts.push(quote(s)); });
      parts.push('-d', quote(cfg.destination || ''));

      var cm = cfg.copy_mode || {};
      flag(cm.purge,             '--purge');
      flag(cm.move_files,        '--move');
      flag(cm.consolidate,       '--consolidate');
      flag(cm.verify_after_copy || (cfg.verify && cfg.verify !== 'None'), '--verify');
      flag(cm.dirs_only,         '--dirs-only');
      flag(cm.preprocess,        '--preprocess');
      flag(cfg.dry_run,          '--dry-run');

      var f = cfg.filter || {};
      each(f.include_files, '--include-files');
      each(f.include_dirs,  '--include-dirs');
      each(f.exclude_files, '--exclude-files');
      each(f.exclude_dirs,  '--exclude-dirs');
      attrs(f.include_file_attrs, [
        ['readonly', '--include-readonly'], ['hidden', '--include-hidden'],
        ['system', '--include-system'], ['archive', '--include-archive'],
        ['compressed', '--include-compressed'], ['not_indexed', '--include-not-indexed'],
        ['encrypted', '--include-encrypted'], ['temporary', '--include-temporary'],
        ['offline', '--include-offline']]);
      attrs(f.exclude_file_attrs, [
        ['readonly', '--exclude-readonly'], ['hidden', '--exclude-hidden'],
        ['system', '--exclude-system'], ['archive', '--exclude-archive'],
        ['compressed', '--exclude-compressed'], ['not_indexed', '--exclude-not-indexed'],
        ['encrypted', '--exclude-encrypted'], ['temporary', '--exclude-temporary'],
        ['offline', '--exclude-offline']]);
      attrs(f.include_dir_attrs, [
        ['readonly', '--include-dir-readonly'], ['hidden', '--include-dir-hidden'],
        ['system', '--include-dir-system'], ['archive', '--include-dir-archive']]);
      attrs(f.exclude_dir_attrs, [
        ['readonly', '--exclude-dir-readonly'], ['hidden', '--exclude-dir-hidden'],
        ['system', '--exclude-dir-system'], ['archive', '--exclude-dir-archive']]);
      num('--include-after',  f.include_after);
      num('--include-before', f.include_before);
      num('--exclude-after',  f.exclude_after);
      num('--exclude-before', f.exclude_before);

      var cp = cfg.compare || {};
      flag(cp.size === 'SkipIfSame',            '--copy-if-size-same');
      flag(cp.size === 'SkipIfDifferent',       '--copy-if-size-diff');
      flag(cp.size === 'SourceLarger',          '--copy-if-src-larger');
      flag(cp.timestamp === 'SkipIfSame',       '--copy-if-ts-same');
      flag(cp.timestamp === 'SkipIfDifferent',  '--copy-if-ts-diff');
      flag(cp.timestamp === 'SourceNewer',      '--copy-if-src-newer');
      var tf = cp.timestamp ? cp.timestamp_fields || {} : {};
      flag(tf.creation,    '--check-created');
      flag(tf.last_access, '--check-last-access');
      flag(tf.last_write,  '--check-last-write');
      // The CLI rejects both together; the engine lets "not exists" win.
      flag(cp.not_exists,                  '--not-exists');
      flag(cp.exists && !cp.not_exists,    '--exists-only');
      flag(cp.attribute_different,         '--copy-if-attrs-diff');
      flag(cp.force_overwrite_readonly,    '--force-overwrite');

      var co = cfg.concurrency || {};
      num('--threads',        co.directory_copy_threads, 4);
      num('--search-threads', co.search_threads, 4);
      num('--file-threads',   co.per_file_copy_threads, 1);
      num('--block-size',     co.file_copy_block_size, 262144);
      num('--queue-depth',    co.search_cache_depth, 256);
      flag(co.no_system_cache,       '--no-cache');
      flag(co.serialize_disk_access, '--serialize-io');
      var priority = { Idle: 'idle', BelowNormal: 'below-normal', AboveNormal: 'above-normal',
                       High: 'high', Realtime: 'realtime' }[co.process_priority];
      if (priority) value('--priority', priority);

      var e = cfg.error || {};
      num('--retries',        e.retry_count, 3);
      num('--retry-interval', e.retry_interval_secs, 5);
      if ((e.fatal_error_codes || []).length) value('--fatal-errors', e.fatal_error_codes.join(','));

      var mt = cfg.metadata || {};
      flag(mt.copy_timestamps, '--copy-timestamps');
      flag(mt.copy_attributes, '--copy-attrs');
      flag(mt.copy_security,   '--copy-security');
      if (mt.copy_security) {
        attrs(mt.security_fields, [
          ['dacl', '--copy-security-dacl'], ['group', '--copy-security-group'],
          ['owner', '--copy-security-owner'], ['sacl', '--copy-security-sacl']]);
      }
      num('--set-date', mt.set_date);
      var am = mt.attribute_mutation || {};
      attrs(am.set, [
        ['readonly', '--set-readonly'], ['hidden', '--set-hidden'], ['system', '--set-system'],
        ['archive', '--set-archive'], ['temporary', '--set-temporary']]);
      attrs(am.clear, [
        ['readonly', '--clear-readonly'], ['hidden', '--clear-hidden'], ['system', '--clear-system'],
        ['archive', '--clear-archive'], ['temporary', '--clear-temporary']]);

      if (cfg.collision && cfg.collision !== 'Skip') value('--collision', cfg.collision.toLowerCase());
      if (cfg.cancellation && cfg.cancellation.cleanup === 'Delete') value('--cancel-cleanup', 'delete');

      var sc = cfg.scheduling || {};
      flag(sc.wait_for_source, '--wait-for-source');
      if (sc.start_after) parts.push('--start-at=' + sc.start_after);
      if (sc.pre_copy_command && sc.pre_copy_command.executable) {
        value('--pre-command', sc.pre_copy_command.executable);
        each(sc.pre_copy_command.args, '--pre-command-arg');
      }
      if (sc.post_copy_command && sc.post_copy_command.executable) {
        value('--post-command', sc.post_copy_command.executable);
        each(sc.post_copy_command.args, '--post-command-arg');
      }
      var cmd = parts.join(' ');
      if (navigator.clipboard) {
        navigator.clipboard.writeText(cmd).then(function () {
          setStatus('CLI command copied to clipboard.');
        });
      } else {
        prompt('CLI command (copy manually):', cmd);
      }
    };

    loadProfiles();
    document.getElementById('queue-list').addEventListener('scroll', vsRender);

    // The content security policy forbids inline handlers, so elements name
    // their handler in data attributes.
    document.addEventListener('click', function (event) {
      var el = event.target.closest('[data-click]');
      if (el && !el.disabled) window[el.dataset.click](el.dataset.arg);
    });
    document.addEventListener('input', function (event) {
      var el = event.target;
      if (el.dataset.input) window[el.dataset.input]();
      if ('mirror' in el.dataset) {
        document.getElementById(el.id + '-val').textContent = el.value;
      }
    });
    document.addEventListener('change', function (event) {
      var el = event.target;
      if (el.dataset.change) window[el.dataset.change]();
    });
