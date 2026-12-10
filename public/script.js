document.addEventListener('DOMContentLoaded', () => {
    const gallery = document.getElementById('gallery');
    const viewer = document.getElementById('viewer');
    const currentImage = document.getElementById('current-image');
    const pageIndicator = document.getElementById('page-indicator');
    const comicTitle = document.getElementById('comic-title');
    const closeBtn = document.getElementById('close-btn');
    const prevBtn = document.getElementById('prev-btn');
    const nextBtn = document.getElementById('next-btn');
    const comicsPathInput = document.getElementById('comics-path');
    const loadPathBtn = document.getElementById('load-path-btn');
    const randomBtn = document.getElementById('random-btn');
    const searchInput = document.getElementById('search-input');
    const sortBySelect = document.getElementById('sort-by');
    const sortDirBtn = document.getElementById('sort-dir-btn');

    let currentComicImages = [];
    let currentComicName = '';
    let currentIndex = 0;
    let allComics = [];
    let preloadCache = [];
    let preloadToken = 0;

    function setSortDir(dir) {
        sortDirBtn.dataset.dir = dir;
        sortDirBtn.innerHTML = dir === 'asc' ? '&#8593; Asc' : '&#8595; Desc';
    }

    // Remember the sort order between runs
    function savePreferences() {
        fetch('/api/preferences', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ sortBy: sortBySelect.value, sortDir: sortDirBtn.dataset.dir })
        }).catch(err => console.error('Error saving preferences:', err));
    }

    // Fetch current settings
    fetch('/api/settings')
        .then(res => res.json())
        .then(data => {
            if (data.sortBy) sortBySelect.value = data.sortBy;
            if (data.sortDir) setSortDir(data.sortDir);
            if (data.path) {
                comicsPathInput.value = data.path;
                loadComics(); // Load comics after getting path
            }
        });

    // Load path button handler
    loadPathBtn.addEventListener('click', () => {
        const newPath = comicsPathInput.value;
        if (!newPath) return;

        fetch('/api/settings', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ path: newPath })
        })
            .then(res => res.json())
            .then(data => {
                if (data.success) {
                    loadComics();
                } else {
                    alert('Failed to update path: ' + (data.error || 'Unknown error'));
                }
            })
            .catch(err => console.error('Error updating settings:', err));
    });

    function loadComics() {
        gallery.innerHTML = ''; // Clear existing
        fetch('/api/comics')
            .then(response => response.json())
            .then(comics => {
                allComics = comics;
                renderGallery();
            })
            .catch(err => console.error('Error fetching comics:', err));
    }

    function getSortedFilteredComics() {
        const query = searchInput.value.trim().toLowerCase();
        const sortKey = sortBySelect.value;
        const dir = sortDirBtn.dataset.dir === 'desc' ? -1 : 1;

        const filtered = query
            ? allComics.filter(c => c.name.toLowerCase().includes(query))
            : allComics.slice();

        filtered.sort((a, b) => {
            let av, bv;
            if (sortKey === 'name') {
                av = (a.name || '').toLowerCase();
                bv = (b.name || '').toLowerCase();
                if (av < bv) return -1 * dir;
                if (av > bv) return 1 * dir;
                return 0;
            }
            av = a[sortKey] ?? 0;
            bv = b[sortKey] ?? 0;
            return (av - bv) * dir;
        });
        return filtered;
    }

    function renderGallery() {
        gallery.innerHTML = '';
        const comics = getSortedFilteredComics();
        if (comics.length === 0) {
            const msg = allComics.length === 0
                ? 'No comics found in this directory.'
                : 'No comics match your search.';
            gallery.innerHTML = `<p style="text-align:center; grid-column: 1/-1;">${msg}</p>`;
            return;
        }
        comics.forEach(comic => {
            const card = document.createElement('div');
            card.className = 'card';
            card.onclick = () => openComic(comic.path, comic.name);

            const img = document.createElement('img');
            img.className = 'card-image';
            img.src = comic.cover || 'placeholder.png';
            img.alt = comic.name;
            img.loading = 'lazy';
            img.onerror = () => { img.src = 'data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxMDAiIGhlaWdodD0iMTAwIiB2aWV3Qm94PSIwIDAgMTAwIDEwMCI+PHJlY3Qgd2lkdGg9IjEwMCIgaGVpZ2h0PSIxMDAiIGZpbGw9IiMzMzMiLz48dGV4dCB4PSI1MCIgeT0iNTAiIGZvbnQtZmFtaWx5PSJzYW5zLXNlcmlmIiBmb250LXNpemU9IjE0IiBmaWxsPSIjZmZmIiB0ZXh0LWFuY2hvcj0ibWlkZGxlIiBkeT0iLjNlbSI+Tm8gSW1hZ2U8L3RleHQ+PC9zdmc+'; };

            const title = document.createElement('div');
            title.className = 'card-title';
            title.textContent = comic.name;

            const meta = document.createElement('div');
            meta.className = 'card-meta';
            meta.textContent = `${comic.pageCount ?? 0} pages`;

            card.appendChild(img);
            card.appendChild(title);
            card.appendChild(meta);
            gallery.appendChild(card);
        });
    }

    function openComic(path, name) {
        currentComicName = name || '';
        fetch(`/api/comic?path=${encodeURIComponent(path)}`)
            .then(response => response.json())
            .then(data => {
                if (data.error) throw new Error(data.error);
                currentComicImages = data.images || [];
                if (!currentComicName) currentComicName = data.name || '';
                if (currentComicImages.length > 0) {
                    currentIndex = 0;
                    updateViewer();
                    viewer.classList.remove('hidden');
                    setTimeout(() => viewer.classList.add('active'), 10);
                    preloadComicImages(currentComicImages);
                } else {
                    alert('This comic has no images.');
                }
            })
            .catch(err => console.error('Error fetching comic details:', err));
    }

    function preloadComicImages(urls) {
        clearPreloadCache();
        const token = ++preloadToken;
        let i = 0;
        const loadNext = () => {
            if (token !== preloadToken || i >= urls.length) return;
            const img = new Image();
            preloadCache.push(img);
            const advance = () => {
                i++;
                loadNext();
            };
            img.onload = advance;
            img.onerror = advance;
            img.src = urls[i];
        };
        loadNext();
    }

    function clearPreloadCache() {
        preloadToken++;
        preloadCache.forEach(img => {
            img.onload = null;
            img.onerror = null;
            img.src = '';
        });
        preloadCache = [];
    }

    function updateViewer() {
        if (currentComicImages.length === 0) return;
        currentImage.src = currentComicImages[currentIndex];
        comicTitle.textContent = currentComicName;
        pageIndicator.textContent = `${currentIndex + 1} / ${currentComicImages.length}`;
    }

    function nextImage(e) {
        e?.stopPropagation();
        if (currentComicImages.length === 0) return;
        currentIndex = (currentIndex + 1) % currentComicImages.length;
        updateViewer();
    }

    function prevImage(e) {
        e?.stopPropagation();
        if (currentComicImages.length === 0) return;
        currentIndex = (currentIndex - 1 + currentComicImages.length) % currentComicImages.length;
        updateViewer();
    }

    function closeViewer() {
        viewer.classList.remove('active');
        setTimeout(() => viewer.classList.add('hidden'), 300);
        currentComicImages = [];
        clearPreloadCache();
    }

    // Event Listeners
    nextBtn.addEventListener('click', nextImage);
    prevBtn.addEventListener('click', prevImage);
    closeBtn.addEventListener('click', closeViewer);

    randomBtn.addEventListener('click', () => {
        if (allComics.length === 0) {
            alert('No comics available to pick from.');
            return;
        }
        const randomComic = allComics[Math.floor(Math.random() * allComics.length)];
        openComic(randomComic.path, randomComic.name);
    });

    searchInput.addEventListener('input', renderGallery);
    sortBySelect.addEventListener('change', () => {
        renderGallery();
        savePreferences();
    });
    sortDirBtn.addEventListener('click', () => {
        setSortDir(sortDirBtn.dataset.dir === 'asc' ? 'desc' : 'asc');
        renderGallery();
        savePreferences();
    });

    // Keyboard navigation
    document.addEventListener('keydown', (e) => {
        if (!viewer.classList.contains('active')) return;

        if (e.key === 'ArrowRight') nextImage();
        if (e.key === 'ArrowLeft') prevImage();
        if (e.key === 'Escape') closeViewer();
    });

    // Click outside image to close (optional, but nice)
    viewer.addEventListener('click', (e) => {
        if (e.target === viewer) closeViewer();
    });
});
