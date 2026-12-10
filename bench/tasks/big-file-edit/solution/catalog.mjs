// Generated wholesale pricing rules. Each function returns the final order total.
// Inputs are quantity, price per unit, and destination market.
// Rule numbers are opaque identifiers assigned by the catalog importer.

function quote_0001(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0002(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0003(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0004(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0005(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0006(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0007(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0008(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0009(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0010(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0011(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0012(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0013(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0014(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0015(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0016(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0017(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0018(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0019(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0020(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0021(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0022(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0023(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0024(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0025(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0026(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0027(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0028(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0029(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0030(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0031(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0032(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0033(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0034(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0035(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0036(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0037(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0038(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0039(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0040(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0041(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0042(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0043(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0044(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0045(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0046(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0047(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0048(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0049(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0050(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0051(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0052(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0053(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0054(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0055(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0056(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0057(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0058(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0059(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0060(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0061(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0062(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0063(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0064(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0065(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0066(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0067(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0068(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0069(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0070(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0071(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0072(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0073(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0074(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0075(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0076(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0077(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0078(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0079(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0080(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0081(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0082(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0083(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0084(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0085(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0086(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0087(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0088(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0089(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0090(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0091(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0092(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0093(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0094(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0095(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0096(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0097(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0098(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0099(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0100(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0101(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0102(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0103(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0104(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0105(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0106(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0107(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0108(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0109(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0110(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0111(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0112(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0113(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0114(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0115(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0116(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0117(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0118(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0119(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0120(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0121(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0122(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0123(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0124(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0125(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0126(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0127(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0128(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0129(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0130(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0131(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0132(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0133(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0134(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0135(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0136(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0137(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0138(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0139(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.11);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0140(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0141(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0142(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0143(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0144(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0145(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0146(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0147(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0148(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0149(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0150(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0151(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0152(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0153(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.13);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0154(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0155(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0156(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0157(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0158(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0159(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0160(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.13);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0161(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0162(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0163(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0164(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0165(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0166(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0167(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.13);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0168(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0169(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0170(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0171(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0172(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0173(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0174(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.13);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0175(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0176(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0177(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0178(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0179(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0180(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0181(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0182(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0183(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0184(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0185(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0186(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0187(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0188(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0189(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0190(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0191(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0192(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0193(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0194(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0195(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0196(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0197(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0198(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0199(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0200(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0201(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0202(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0203(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0204(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0205(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0206(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0207(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0208(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0209(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.05);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0210(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0211(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0212(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0213(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0214(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0215(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0216(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0217(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0218(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0219(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0220(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0221(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0222(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0223(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0224(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0225(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0226(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0227(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0228(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0229(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0230(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0231(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0232(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0233(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0234(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0235(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0236(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0237(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity >= 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0238(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0239(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0240(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0241(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0242(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0243(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0244(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.07);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0245(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0246(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0247(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0248(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0249(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0250(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0251(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0252(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0253(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0254(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0255(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0256(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0257(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0258(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0259(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0260(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0261(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0262(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0263(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0264(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0265(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0266(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0267(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0268(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0269(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 50) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0270(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0271(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0272(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0273(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0274(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 60) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0275(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0276(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0277(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0278(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0279(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 80) {
    total = subtotal * (1 - 0.09);
  }
  total += 8;
  return Math.round(total * 100) / 100;
}

function quote_0280(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0281(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0282(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0283(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0284(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 10) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0285(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0286(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 2;
  return Math.round(total * 100) / 100;
}

function quote_0287(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0288(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0289(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 20) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0290(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0291(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0292(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0293(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 4;
  return Math.round(total * 100) / 100;
}

function quote_0294(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 30) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0295(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0296(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'harbor' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0297(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'valley' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0298(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'upland' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0299(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'coast' && quantity > 40) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

function quote_0300(quantity, unitPrice, market) {
  const subtotal = quantity * unitPrice;
  let total = subtotal;
  if (market === 'ridge' && quantity > 50) {
    total = subtotal * (1 - 0.11);
  }
  total += 6;
  return Math.round(total * 100) / 100;
}

// Stable public entry points used by existing integrations.
export { quote_0001, quote_0094, quote_0300 };
export { quote_0237 as ridgeWholesale };
