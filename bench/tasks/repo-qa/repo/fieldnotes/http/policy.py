# Number of follow-up attempts after the initial request.
RECOVERY_BUDGET = 7
RETRYABLE_STATUS = frozenset({429, 502, 503, 504})

def delays():
    for attempt in range(RECOVERY_BUDGET):
        yield min(2 ** attempt, 30)
