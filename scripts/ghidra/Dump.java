import ghidra.app.script.GhidraScript;
import ghidra.program.model.listing.Data;
import ghidra.program.model.listing.DataIterator;
import ghidra.program.model.listing.Function;

import java.io.File;
import java.io.FileWriter;
import java.io.PrintWriter;

/**
 * Export a program's function inventory and its defined strings as TSV.
 *
 * Run it as a post script on an analysed program, or with `-process` and
 * `-noanalysis` afterwards. The default output directory is
 * `/tmp/dkii-ghidra/dump`; pass another directory as the first script
 * argument to override it.
 */
public class Dump extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        String outDir = args.length > 0 ? args[0] : "/tmp/dkii-ghidra/dump";
        new File(outDir).mkdirs();

        try (PrintWriter w = new PrintWriter(new FileWriter(outDir + "/functions.tsv"))) {
            for (Function f : currentProgram.getFunctionManager().getFunctions(true)) {
                w.println(f.getEntryPoint() + "\t" + f.getName() + "\t" + f.getBody().getNumAddresses());
            }
        }

        try (PrintWriter w = new PrintWriter(new FileWriter(outDir + "/strings.tsv"))) {
            DataIterator it = currentProgram.getListing().getDefinedData(true);
            while (it.hasNext() && !monitor.isCancelled()) {
                Data d = it.next();
                Object value = d.getValue();
                if (value instanceof String) {
                    String s = value.toString().replace("\n", " ").replace("\r", " ");
                    if (!s.isEmpty()) {
                        w.println(d.getAddress() + "\t" + s);
                    }
                }
            }
        }
        println("Dump wrote " + outDir);
    }
}
