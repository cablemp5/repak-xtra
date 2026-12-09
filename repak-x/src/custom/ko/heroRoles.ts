// repakxtra: the KO Editor's hero list groups heroes by role. The game files the editor reads have no role, so this is a
// list by hero id, from the game's costume id list (2026-10-25). Deadpool (1057) has no role there, and a hero added
// later shows under Other heroes until here, never missing.
import characters from '../../data/character_data.json'

export type HeroRole = 'Vanguard' | 'Duelist' | 'Strategist' | 'Other heroes'
export const ROLE_ORDER: HeroRole[] = ['Vanguard', 'Duelist', 'Strategist', 'Other heroes']

const ROLES: Record<Exclude<HeroRole, 'Other heroes'>, number[]> = {
  Vanguard: [1011, 1018, 1022, 1027, 1035, 1037, 1039, 1042, 1051, 1053, 1056, 1062, 1065, 1066],
  Duelist: [1014, 1015, 1017, 1021, 1024, 1026, 1029, 1030, 1032, 1033, 1034, 1036, 1038, 1040, 1041, 1043, 1044, 1045, 1048, 1049, 1052, 1054, 1055,
    1059, 1061, 1063, 1067],
  Strategist: [1016, 1020, 1023, 1025, 1028, 1031, 1046, 1047, 1050, 1058, 1060, 1064, 1068],
}
const BY_ID = new Map(Object.entries(ROLES).flatMap(([role, ids]) => ids.map(id => [String(id), role as HeroRole])))
export const heroRole = (id: string): HeroRole => BY_ID.get(id) ?? 'Other heroes'

if (import.meta.env?.DEV) {
  const all = Object.values(ROLES).flat()
  console.assert(new Set(all).size === all.length, 'a hero has one role')
  // no role to look up: Deadpool, the heroes the modding notes' costume list does not carry yet (1069 to 1071, give them a role here once known), and the bots (4000 and up)
  const NO_ROLE = new Set(['1057', '1069', '1070', '1071'])
  const unplaced = [...new Set(characters.map(c => c.id))].filter(id => Number(id) < 4000 && !NO_ROLE.has(id) && heroRole(id) === 'Other heroes')
  console.assert(unplaced.length === 0, 'every hero in character_data.json has a role', unplaced)
}
