from .summary import summarize


def render_report(parcels, declared_grams):
    """Render a verified manifest summary for the dispatch desk."""
    totals = summarize(parcels)
    if abs(totals["grams"] - declared_grams) > 0.01:
        raise ValueError("manifest weight does not match declared total")
    return f'{totals["count"]} parcels | {totals["grams"]:.0f} g'
