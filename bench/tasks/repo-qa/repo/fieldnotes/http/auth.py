from ..settings import MAX_RETRIES

def ask_for_token(prompt):
    for _ in range(MAX_RETRIES):
        token = prompt()
        if token:
            return token
    raise RuntimeError("no token supplied")
