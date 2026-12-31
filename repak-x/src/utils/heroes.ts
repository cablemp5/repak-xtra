/**
 * Hero/character detection utilities
 */

import characterDataStatic from '../data/character_data.json';

/** Hero id Repak-X assigns to Project Galacta (via its WBP_Galacta asset). */
export const PROJECT_GALACTA_HERO_ID = '4017';

// Loading another mod replaces the details map, but an unchanged row keeps its file list.
const galacta = new WeakMap<string[], boolean>()
export function hasGalacta(files: string[]): boolean {
    const saved = galacta.get(files)
    if (saved !== undefined) return saved
    const found = files.some(f => f.toLowerCase().includes('wbp_galacta'))
    galacta.set(files, found)
    return found
}

/**
 * Detects hero names from a list of file paths
 * Uses regex patterns matching the backend logic for character IDs
 * 
 * @param {string[]} files - Array of file paths
 * @returns {string[]} Array of detected hero names
 */
const heroesOf = new WeakMap<string[], string[]>()
/** Kept per file list: the hero filter asks again for every mod at each click and search. */
export function detectHeroes(files: string[]): string[] {
    let heroes = heroesOf.get(files);
    if (!heroes) heroesOf.set(files, (heroes = readHeroes(files)));
    return heroes;
}

function readHeroes(files: string[]): string[] {
    const heroIds = new Set<string>();

    // Regex patterns matching backend logic
    const pathRegex = /(?:Characters|Hero_ST|Hero)\/(\d{4})/;
    const filenameRegex = /[_/](10\d\d)(\d{3})/;

    files.forEach(file => {
        // WBP_Galacta has no numeric hero ID in its path/filename, so it's
        // special-cased directly by name (mirrors backend logic).
        if (file.toLowerCase().includes('wbp_galacta')) {
            heroIds.add(PROJECT_GALACTA_HERO_ID);
            return;
        }

        // Check path first - primary detection method
        const pathMatch = file.match(pathRegex);
        if (pathMatch) {
            heroIds.add(pathMatch[1]);
            return; // Skip filename check to avoid false positives from shared assets
        }

        // Fallback: Check filename only if path didn't match
        const filename = file.split('/').pop() || '';
        if (!filename.toLowerCase().startsWith('mi_')) {
            const filenameMatch = filename.match(filenameRegex);
            if (filenameMatch) {
                heroIds.add(filenameMatch[1]);
            }
        }
    });

    // Map IDs to names
    const heroNames = new Set<string>();
    heroIds.forEach(id => {
        const char = characterDataStatic.find(c => c.id === id);
        if (char) {
            heroNames.add(char.name);
        }
    });

    return Array.from(heroNames);
}

/**
 * Detects heroes with custom character data (for dynamic updates)
 * 
 * @param {string[]} files - Array of file paths
 * @param {Object[]} characterData - Character data array
 * @returns {string[]} Array of detected hero names
 */
export function detectHeroesWithData(files: string[], characterData: any[]): string[] {
    const heroIds = new Set<string>();

    const pathRegex = /(?:Characters|Hero_ST|Hero)\/(\d{4})/;
    const filenameRegex = /[_/](10\d\d)(\d{3})/;

    files.forEach(file => {
        // WBP_Galacta has no numeric hero ID in its path/filename, so it's
        // special-cased directly by name (mirrors backend logic).
        if (file.toLowerCase().includes('wbp_galacta')) {
            heroIds.add(PROJECT_GALACTA_HERO_ID);
            return;
        }

        const pathMatch = file.match(pathRegex);
        if (pathMatch) {
            heroIds.add(pathMatch[1]);
            return;
        }

        const filename = file.split('/').pop() || '';
        if (!filename.toLowerCase().startsWith('mi_')) {
            const filenameMatch = filename.match(filenameRegex);
            if (filenameMatch) {
                heroIds.add(filenameMatch[1]);
            }
        }
    });

    const heroNames = new Set<string>();
    heroIds.forEach(id => {
        const char = characterData.find((c: any) => c.id === id);
        if (char) {
            heroNames.add(char.name);
        }
    });

    return Array.from(heroNames);
}

if (import.meta.env.DEV) {
    const twice = ['Marvel/Characters/1011/x.uasset'];
    const galactaFiles = [...twice, 'Marvel/UI/Wbp_GALACTA.uasset']
    console.assert(!hasGalacta(twice) && hasGalacta(galactaFiles) && !hasGalacta(twice) && hasGalacta(galactaFiles), 'Project Galacta follows each file list independently')
    console.assert(detectHeroes(twice) === detectHeroes(twice), 'the heroes of one file list are read once');
    for (const { id, name } of characterDataStatic.filter(c => c.id.startsWith('10'))) {
        const file = [`Marvel/Shared/T_${id}001_D.uasset`];
        console.assert(detectHeroes(file)[0] === name && detectHeroesWithData(file, characterDataStatic)[0] === name, 'hero not found from a file name', id);
    }
}
