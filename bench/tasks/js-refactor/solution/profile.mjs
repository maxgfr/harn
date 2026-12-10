import { fetchUser } from './users.mjs';
export function profile(id) {
  const user = fetchUser(id);
  return user ? user.name : 'Unknown';
}
