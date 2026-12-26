// BrowserOps Console — API client
class ApiError extends Error {
  constructor(code, message, status) {
    super(message);
    this.code = code;
    this.status = status;
  }
}

async function api(path, opts = {}) {
  const init = { method: opts.method || 'GET', credentials: 'same-origin', headers: {} };
  if (opts.body !== undefined) {
    init.headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(opts.body);
  }
  let res;
  try {
    res = await fetch(path, init);
  } catch (e) {
    throw new ApiError('NETWORK', 'Cannot reach the console backend — is the server running?', 0);
  }
  if (res.status === 401 && !path.startsWith('/api/auth/login')) {
    window.dispatchEvent(new CustomEvent('bo:unauthorized'));
    throw new ApiError('AUTH_REQUIRED', 'Session expired — please sign in again.', 401);
  }
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch (e) { /* non-JSON */ }
  if (!res.ok) {
    const e = (data && data.error) || {};
    throw new ApiError(e.code || 'ERROR', e.message || ('Request failed (' + res.status + ')'), res.status);
  }
  return data;
}

window.API = {
  get: (p) => api(p),
  post: (p, b) => api(p, { method: 'POST', body: b || {} }),
  put: (p, b) => api(p, { method: 'PUT', body: b || {} }),
  patch: (p, b) => api(p, { method: 'PATCH', body: b || {} }),
  del: (p) => api(p, { method: 'DELETE' }),
  ApiError,
};
