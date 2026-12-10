from .codec import decode
from .http.adapter import request
from .settings import DEFAULT_ENDPOINT

def observations(transport, endpoint=DEFAULT_ENDPOINT):
    return decode(request(transport, endpoint + "/observations"))
